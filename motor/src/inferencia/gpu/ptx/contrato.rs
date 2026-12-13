//! Contrato numérico del PTX emitido, comprobado SOBRE EL TEXTO.
//!
//! Por qué existe y por qué mira el texto y no el constructor: la promesa del motor es que la
//! gráfica da los MISMOS bits en cualquier NVIDIA, controlador y sistema. Eso solo se sostiene si
//! el compilador del controlador (ptxas) no puede reescribir las cuentas, y en PTX puede: según
//! la ISA, una suma o un producto de reales SIN modificador de redondeo es candidato a fundirse
//! en un `fma` (un único redondeo en vez de dos, otros bits). El prototipo lo escribía así y
//! solo daba lo mismo por casualidad del planificador. Aquí la regla es estructural: toda
//! operación de reales lleva `.rn` y no existe ninguna aproximada, ningún `.ftz` ni ninguna
//! atómica de reales (el orden de una atómica depende de la planificación: no es determinista).
//!
//! Lo usan dos sitios con la MISMA función (una sola fuente de verdad, sin reglas duplicadas):
//! `Modulo::texto` del emisor, que se niega a devolver un módulo que la incumpla, y la prueba de
//! contrato de `tests/ptx_emisor.rs`.
//!
//! Puerta pública: [`revisar_texto`].

use std::collections::HashSet;

/// Modificadores de redondeo que ptxas respeta de forma explícita (reales y conversiones a
/// entero).
const REDONDEOS: [&str; 8] = ["rn", "rz", "rm", "rp", "rni", "rzi", "rmi", "rpi"];

/// Operaciones de reales con un único resultado correctamente redondeado cuando llevan `.rn`.
/// `mad` y `rcp` entran porque sin redondeo también son aproximables o fundibles.
const ARITMETICAS: [&str; 8] = ["add", "sub", "mul", "fma", "div", "sqrt", "rcp", "mad"];

/// Instrucciones que solo existen como aproximación (sin variante exacta en PTX).
const APROXIMADAS: [&str; 6] = ["ex2", "lg2", "rsqrt", "sin", "cos", "tanh"];

/// Modificadores prohibidos en cualquier instrucción: `.approx` y `.full` son resultados con
/// error de varios ulp, `.ftz` aplasta los subnormales a cero (el procesador no lo hace).
const PROHIBIDOS: [&str; 3] = ["approx", "full", "ftz"];

/// Tipos reales de PTX.
fn es_real(tipo: &str) -> bool {
    matches!(tipo, "f16" | "f32" | "f64" | "bf16" | "f16x2" | "bf16x2")
}

/// Mnemónico de una línea de instrucción (sin la guarda `@%p` ni los operandos) y el resto.
fn partir(linea: &str) -> (&str, &str) {
    let mut s = linea.trim();
    if s.starts_with('@') {
        s = s
            .split_once(char::is_whitespace)
            .map_or("", |(_, r)| r.trim());
    }
    s.split_once(char::is_whitespace)
        .map_or((s, ""), |(m, r)| (m, r.trim()))
}

/// Comprueba las reglas numéricas de UNA instrucción; devuelve el motivo si la incumple.
fn revisar_instruccion(mnemonico: &str) -> Option<String> {
    let partes: Vec<&str> = mnemonico.split('.').collect();
    let op = partes[0];
    if let Some(p) = partes.iter().find(|p| PROHIBIDOS.contains(p)) {
        return Some(format!("modificador prohibido `.{p}`"));
    }
    if APROXIMADAS.contains(&op) {
        return Some(format!("instrucción aproximada `{op}`"));
    }
    let real = partes.iter().any(|p| es_real(p));
    let redondeo = partes.iter().any(|p| REDONDEOS.contains(p));
    match op {
        "atom" | "red" if real => Some("atómica de reales (orden no determinista)".to_string()),
        _ if ARITMETICAS.contains(&op) && real && !partes.contains(&"rn") => Some(
            "operación de reales sin `.rn` explícito (ptxas podría fundirla en un fma)".to_string(),
        ),
        "cvt" if partes.len() >= 3 => {
            let (destino, origen) = (partes[partes.len() - 2], partes[partes.len() - 1]);
            // Ensanchar un real (f16 -> f32, f32 -> f64) es exacto y PTX no admite redondeo;
            // todo lo demás que toque un real (entero <-> real, estrechar) debe llevarlo.
            let exacta = (es_real(destino) && es_real(origen) && ancho(destino) > ancho(origen))
                || (!es_real(destino) && !es_real(origen));
            if !exacta && !redondeo {
                Some("conversión con real sin modo de redondeo explícito".to_string())
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Anchura en bits de un tipo real (solo para decidir si una conversión ensancha).
fn ancho(tipo: &str) -> u32 {
    match tipo {
        "f64" => 64,
        "f32" => 32,
        _ => 16,
    }
}

/// Estado de un núcleo (`.entry`) mientras se revisa: los registros y etiquetas son locales a
/// cada función, así que dos núcleos pueden repetir nombres sin conflicto.
#[derive(Default)]
struct Entrada {
    registros: Vec<(String, u32)>,
    definidas: HashSet<String>,
    usadas: HashSet<String>,
    nombre: String,
}

impl Entrada {
    /// Cierra el núcleo: toda etiqueta usada debe estar definida y viceversa.
    fn cerrar(&self, fallos: &mut Vec<String>) {
        for e in self.usadas.difference(&self.definidas) {
            fallos.push(format!(
                "{}: etiqueta `{e}` usada y no definida",
                self.nombre
            ));
        }
        for e in self.definidas.difference(&self.usadas) {
            fallos.push(format!(
                "{}: etiqueta `{e}` definida y no usada",
                self.nombre
            ));
        }
    }

    /// Anota `.reg .TIPO %pre<N>;`.
    fn declarar(&mut self, linea: &str) {
        if let Some((pre, n)) = linea.split_once('%').and_then(|(_, r)| r.split_once('<')) {
            if let Ok(n) = n.trim_end_matches(">;").parse::<u32>() {
                self.registros.push((pre.to_string(), n));
            }
        }
    }

    /// Todo `%prefijoNUM` de la línea debe estar declarado y dentro de la cuenta. Los registros
    /// especiales (`%tid.x`...) no llevan dígitos tras las letras y se ignoran.
    fn revisar_registros(&self, linea: &str, n: usize, fallos: &mut Vec<String>) {
        let b = linea.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] != b'%' {
                i += 1;
                continue;
            }
            let ini = i + 1;
            let mut j = ini;
            while j < b.len() && b[j].is_ascii_lowercase() {
                j += 1;
            }
            let k = j;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            if k < j {
                let (pre, num) = (
                    &linea[ini..k],
                    linea[k..j].parse::<u32>().unwrap_or(u32::MAX),
                );
                let declarado = self.registros.iter().find(|(p, _)| p == pre);
                if !declarado.is_some_and(|(_, cuenta)| num < *cuenta) {
                    fallos.push(format!("línea {n}: registro `%{pre}{num}` sin declarar"));
                }
            }
            i = j.max(i + 1);
        }
    }
}

/// Revisa un módulo PTX entero y devuelve todos los incumplimientos (vacío = cumple): reglas
/// numéricas por instrucción, registros declarados y etiquetas definidas y usadas.
pub fn revisar_texto(texto: &str) -> Vec<String> {
    let mut fallos = Vec::new();
    let mut actual = Entrada::default();
    let mut hay_entrada = false;
    for (i, cruda) in texto.lines().enumerate() {
        let n = i + 1;
        let linea = cruda.trim();
        if linea.is_empty() || linea.starts_with("//") {
            continue;
        }
        if linea.starts_with(".visible .entry") || linea.starts_with(".entry") {
            if hay_entrada {
                actual.cerrar(&mut fallos);
            }
            hay_entrada = true;
            let nombre = linea.rsplit(' ').next().unwrap_or("").trim_end_matches('(');
            actual = Entrada {
                nombre: nombre.to_string(),
                ..Entrada::default()
            };
            continue;
        }
        if linea.starts_with(".reg") {
            actual.declarar(linea);
            continue;
        }
        if linea.starts_with('.') || matches!(linea, "{" | "}" | ")") {
            continue;
        }
        if let Some(etiqueta) = linea.strip_suffix(':') {
            if !actual.definidas.insert(etiqueta.to_string()) {
                fallos.push(format!(
                    "línea {n}: etiqueta `{etiqueta}` definida dos veces"
                ));
            }
            continue;
        }
        let instruccion = linea.strip_suffix(';').unwrap_or(linea);
        let (mnemonico, operandos) = partir(instruccion);
        if let Some(motivo) = revisar_instruccion(mnemonico) {
            fallos.push(format!("línea {n}: `{instruccion}`: {motivo}"));
        }
        if mnemonico.split('.').next() == Some("bra") {
            actual.usadas.insert(operandos.to_string());
        }
        actual.revisar_registros(instruccion, n, &mut fallos);
    }
    if hay_entrada {
        actual.cerrar(&mut fallos);
    }
    fallos
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Módulo mínimo válido alrededor de `cuerpo` (con un registro de cada clase declarado).
    fn modulo(cuerpo: &str) -> String {
        format!(
            ".visible .entry k(\n\t.param .u64 p\n)\n{{\n\t.reg .b32 %r<4>;\n\t.reg .f32 %f<4>;\n\t.reg .pred %p<2>;\n{cuerpo}\n}}\n"
        )
    }

    fn fallos(cuerpo: &str) -> Vec<String> {
        revisar_texto(&modulo(cuerpo))
    }

    #[test]
    fn acepta_lo_exacto() {
        let ok = "\tadd.rn.f32 %f0, %f1, %f2;\n\tfma.rn.f32 %f0, %f1, %f2, %f3;\n\tcvt.rn.f32.s32 %f0, %r1;\n\tcvt.f32.f16 %f0, %r1;\n\tcvt.s64.s32 %r0, %r1;\n\tmov.u32 %r0, %tid.x;\n\t@%p0 bra $L_a_0;\n$L_a_0:\n\tret;";
        assert_eq!(fallos(ok), Vec::<String>::new());
    }

    #[test]
    fn rechaza_reales_sin_redondeo() {
        for malo in [
            "add.f32 %f0, %f1, %f2",
            "mul.f32 %f0, %f1, %f2",
            "fma.f32 %f0, %f1, %f2, %f3",
            "sub.f32 %f0, %f1, %f2",
            "div.f32 %f0, %f1, %f2",
            "sqrt.f32 %f0, %f1",
            "rcp.f32 %f0, %f1",
            "mad.f32 %f0, %f1, %f2, %f3",
            "cvt.f32.s32 %f0, %r1",
            "cvt.f16.f32 %r0, %f1",
        ] {
            assert_eq!(fallos(&format!("\t{malo};")).len(), 1, "{malo}");
        }
    }

    #[test]
    fn rechaza_aproximadas_ftz_y_atomicas() {
        for malo in [
            "ex2.approx.f32 %f0, %f1",
            "rcp.approx.f32 %f0, %f1",
            "add.rn.ftz.f32 %f0, %f1, %f2",
            "tanh.approx.f32 %f0, %f1",
            "div.full.f32 %f0, %f1, %f2",
            "atom.global.add.f32 %f0, [%r1], %f2",
            "red.global.add.f32 [%r1], %f2",
            "rsqrt.approx.f32 %f0, %f1",
        ] {
            assert!(!fallos(&format!("\t{malo};")).is_empty(), "{malo}");
        }
    }

    #[test]
    fn rechaza_registros_y_etiquetas_incoherentes() {
        assert_eq!(fallos("\tmov.u32 %r9, %tid.x;").len(), 1);
        assert_eq!(fallos("\tmov.u32 %r0, %zz1;").len(), 1);
        assert_eq!(fallos("\tbra $L_x_0;").len(), 1);
        assert_eq!(fallos("$L_x_0:").len(), 1);
        assert_eq!(fallos("$L_x_0:\n$L_x_0:\n\tbra $L_x_0;").len(), 1);
    }

    #[test]
    fn la_guarda_no_oculta_la_instruccion() {
        assert_eq!(fallos("\t@%p0 add.f32 %f0, %f1, %f2;").len(), 1);
    }
}
