//! Constructor genérico de módulos PTX: todo texto, sin `unsafe` ni dependencias.
//!
//! Por qué un emisor propio y no C++ con `nvcc` (decisión del dueño: código propio en Rust, nada
//! de programas externos ni de CUDA Toolkit en la máquina del usuario): el motor escribe sus
//! núcleos como TEXTO PTX y el controlador de la gráfica lo traduce al cargar. Lo que en C++ hace
//! `#pragma unroll` lo hace aquí un `for` de Rust al generar el texto; la asignación de registros
//! físicos y la planificación son de ptxas.
//!
//! Dos garantías de construcción, que son el motivo de que este módulo no sea un simple
//! `format!`:
//! - Redondeo explícito. En PTX una suma o un producto de reales sin `.rn` puede fundirse en un
//!   `fma` y cambiar los bits (incidente del prototipo, que los escribía así). Las operaciones de
//!   reales solo se emiten por los métodos tipados de [`Nucleo`] (en `reales.rs`, para que este
//!   fichero sea solo el constructor), que ponen `.rn` siempre; y
//!   quien escriba una a mano con la macro `e!` sin él no llega a ninguna
//!   parte, porque [`Modulo::texto`] pasa el contrato de `contrato.rs` sobre el resultado y
//!   devuelve error. No depende de acordarse.
//! - Determinismo. Mismo código, mismo texto byte a byte (sin `HashMap`, sin fechas, sin rutas):
//!   la prueba que compara con las copias de `tests/datos/ptx/` solo tiene sentido así.
//!
//! Constantes reales: SIEMPRE en hexadecimal desde `to_bits()` (`reales::hex_f32`); un decimal en
//! el texto podría no ser la constante exacta del procesador.

use super::contrato;
use crate::error::ErrorPtx;
use crate::inferencia::dispositivo::Variante;
use std::fmt::{self, Write};

/// Clase de un registro virtual. Son virtuales: ptxas los asigna a físicos, así que se pueden
/// crear sin límite y solo se paga lo que de verdad vive a la vez.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Clase {
    /// 16 bits sin tipo: es donde PTX guarda un f16 (`cvt.rn.f16.f32` escribe un `.b16`).
    B16,
    B32,
    B64,
    F32,
    F64,
    Pred,
}

impl Clase {
    /// Posición en la tabla de cuentas y orden de declaración de los `.reg`.
    const TODAS: [Clase; 6] = [
        Clase::B16,
        Clase::B32,
        Clase::F32,
        Clase::B64,
        Clase::F64,
        Clase::Pred,
    ];

    fn prefijo(self) -> &'static str {
        match self {
            Clase::B16 => "%rs",
            Clase::B32 => "%r",
            Clase::B64 => "%rd",
            Clase::F32 => "%f",
            Clase::F64 => "%fd",
            Clase::Pred => "%p",
        }
    }

    fn tipo(self) -> &'static str {
        match self {
            Clase::B16 => ".b16",
            Clase::B32 => ".b32",
            Clase::B64 => ".b64",
            Clase::F32 => ".f32",
            Clase::F64 => ".f64",
            Clase::Pred => ".pred",
        }
    }

    fn indice(self) -> usize {
        Self::TODAS.iter().position(|c| *c == self).unwrap_or(0)
    }
}

/// Registro virtual: clase y número.
#[derive(Clone, Copy)]
pub(super) struct Reg {
    clase: Clase,
    n: u32,
}

impl fmt::Display for Reg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}", self.clase.prefijo(), self.n)
    }
}

/// Etiqueta con nombre único dentro del núcleo (`$L_base_N`): permite anidar bucles y repetir
/// estructuras sin los choques de nombres fijos del prototipo.
pub(super) struct Etiqueta(String);

impl fmt::Display for Etiqueta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Símbolo de memoria compartida declarado en el núcleo.
pub(super) struct Simbolo(String);

/// Tipo de un parámetro de núcleo. `U64` es siempre un puntero a memoria de vídeo (lo único que
/// emite `Nucleo::param_puntero`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoParam {
    /// Puntero a memoria de vídeo.
    U64,
    /// Entero de 32 bits.
    U32,
}

/// Firma de un núcleo: su nombre de entrada y sus parámetros (nombre corto y tipo) en orden.
///
/// Por qué viaja con el texto: el controlador no valida los argumentos de un lanzamiento (un
/// puntero donde se esperaba un entero es un acceso fuera de límites en la gráfica, que deja el
/// proceso inservible), así que el anfitrión los comprueba contra ESTA lista, la misma de la que
/// salió el `.param` del texto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Firma {
    /// Nombre de entrada del núcleo.
    pub nombre: String,
    /// Parámetros en orden: nombre corto y tipo.
    pub parametros: Vec<(String, TipoParam)>,
}

impl TipoParam {
    fn nombre(self) -> &'static str {
        match self {
            TipoParam::U64 => "u64",
            TipoParam::U32 => "u32",
        }
    }
}

/// Límites de ocupación del núcleo.
pub(super) struct Limites {
    pub(super) max_hilos: u32,
    /// `.minnctapersm`: bloques residentes por multiprocesador que se exigen a ptxas. Sin
    /// pedirlo, el producto salía con 134 registros por hilo, un solo bloque por multiprocesador
    /// y un 29 % más lento (medida del prototipo); con 2 baja a 128 y alcanza al de `nvcc`.
    pub(super) min_bloques_por_sm: Option<u32>,
}

/// Un núcleo en construcción. Se crea con [`Nucleo::nuevo`], se rellena y se entrega a
/// [`Modulo`], que lo escribe.
pub(super) struct Nucleo {
    nombre: String,
    limites: Limites,
    /// Firma: nombre y tipo, en orden. Es lo que el anfitrión comprobará antes de lanzar.
    params: Vec<(String, TipoParam)>,
    cuerpo: String,
    cuentas: [u32; 6],
    compartidas: Vec<String>,
    etiquetas: u32,
}

impl Nucleo {
    pub(super) fn nuevo(nombre: &str, limites: Limites) -> Self {
        Nucleo {
            nombre: nombre.to_string(),
            limites,
            params: Vec::new(),
            cuerpo: String::new(),
            cuentas: [0; 6],
            compartidas: Vec::new(),
            etiquetas: 0,
        }
    }

    /// Firma del núcleo tal como la declara el texto.
    pub(super) fn firma(&self) -> Firma {
        Firma {
            nombre: self.nombre.clone(),
            parametros: self.params.clone(),
        }
    }

    /// Registro nuevo de la clase dada.
    pub(super) fn reg(&mut self, clase: Clase) -> Reg {
        let i = clase.indice();
        self.cuentas[i] += 1;
        Reg {
            clase,
            n: self.cuentas[i] - 1,
        }
    }

    /// `N` registros nuevos de la misma clase.
    pub(super) fn regs<const N: usize>(&mut self, clase: Clase) -> [Reg; N] {
        std::array::from_fn(|_| self.reg(clase))
    }

    /// Añade una instrucción (pone el `;`). Escribir en un `String` no falla.
    pub(super) fn ins(&mut self, a: fmt::Arguments<'_>) {
        let _ = writeln!(self.cuerpo, "\t{a};");
    }

    /// Parámetro puntero: lo carga y lo pasa a dirección global (`cvta`), que es lo que usan
    /// las cargas `ld.global`.
    pub(super) fn param_puntero(&mut self, nombre: &str) -> Reg {
        self.params.push((nombre.to_string(), TipoParam::U64));
        let crudo = self.reg(Clase::B64);
        let global = self.reg(Clase::B64);
        let simbolo = format!("{}_{nombre}", self.nombre);
        self.ins(format_args!("ld.param.u64 {crudo}, [{simbolo}]"));
        self.ins(format_args!("cvta.to.global.u64 {global}, {crudo}"));
        global
    }

    /// Parámetro entero de 32 bits.
    pub(super) fn param_u32(&mut self, nombre: &str) -> Reg {
        self.params.push((nombre.to_string(), TipoParam::U32));
        let d = self.reg(Clase::B32);
        let simbolo = format!("{}_{nombre}", self.nombre);
        self.ins(format_args!("ld.param.u32 {d}, [{simbolo}]"));
        d
    }

    /// Etiqueta nueva y única; se coloca con [`Nucleo::poner`].
    pub(super) fn etiqueta_nueva(&mut self, base: &str) -> Etiqueta {
        let e = Etiqueta(format!("$L_{base}_{}", self.etiquetas));
        self.etiquetas += 1;
        e
    }

    /// Coloca la etiqueta en este punto del código.
    pub(super) fn poner(&mut self, e: &Etiqueta) {
        let _ = writeln!(self.cuerpo, "{e}:");
    }

    /// Declara memoria compartida estática. Devuelve el símbolo para tomar su dirección con
    /// [`Nucleo::direccion`].
    pub(super) fn compartida(&mut self, nombre: &str, bytes: u32, alineacion: u32) -> Simbolo {
        self.compartidas.push(format!(
            "\t.shared .align {alineacion} .b8 {nombre}[{bytes}];\n"
        ));
        Simbolo(nombre.to_string())
    }

    /// Dirección (32 bits) de un símbolo de memoria compartida.
    pub(super) fn direccion(&mut self, s: &Simbolo) -> Reg {
        let d = self.reg(Clase::B32);
        let n = &s.0;
        self.ins(format_args!("mov.u32 {d}, {n}"));
        d
    }
}

/// Emite una instrucción sin destino nuevo.
macro_rules! e {
    ($k:expr, $($t:tt)*) => { $k.ins(format_args!($($t)*)) };
}
/// Crean un registro de la clase dada (`r` b32, `d` b64, `p` predicado) y emiten la instrucción;
/// el primer `{}` es el destino. La ruta es absoluta para que funcionen desde cualquier núcleo
/// sin importar `Clase`. Para reales NO hay macro a propósito: van por los métodos tipados.
macro_rules! r {
    ($k:expr, $s:literal) => {{
        let d = $k.reg($crate::inferencia::gpu::ptx::emisor::Clase::B32);
        $k.ins(format_args!($s, d));
        d
    }};
}
macro_rules! d {
    ($k:expr, $s:literal) => {{
        let d = $k.reg($crate::inferencia::gpu::ptx::emisor::Clase::B64);
        $k.ins(format_args!($s, d));
        d
    }};
}
macro_rules! p {
    ($k:expr, $s:literal) => {{
        let d = $k.reg($crate::inferencia::gpu::ptx::emisor::Clase::Pred);
        $k.ins(format_args!($s, d));
        d
    }};
}
pub(super) use {d, e, p, r};

/// Versión de la ISA de PTX (`.version`).
pub(super) struct Isa {
    pub(super) mayor: u8,
    pub(super) menor: u8,
}

/// Arquitectura de destino (`.target`).
pub(super) enum Destino {
    /// Ampere y posteriores: tiene `mma` entero m16n8k32.
    Sm80,
    /// Pascal a Turing: tiene `dp4a` pero no esa forma de `mma`.
    Sm61,
}

impl Destino {
    /// Destino de cada variante de producto (la capacidad mínima de cada una la fija
    /// `dispositivo::eleccion`).
    pub(super) fn para(v: Variante) -> Self {
        match v {
            Variante::Tensores => Destino::Sm80,
            Variante::Dp4a => Destino::Sm61,
        }
    }

    fn nombre(&self) -> &'static str {
        match self {
            Destino::Sm80 => "sm_80",
            Destino::Sm61 => "sm_61",
        }
    }
}

/// Módulo PTX: cabecera y núcleos en el orden dado.
pub(super) struct Modulo {
    pub(super) isa: Isa,
    pub(super) destino: Destino,
    pub(super) nucleos: Vec<Nucleo>,
}

impl Modulo {
    /// Escribe el módulo y lo pasa por el contrato numérico: si el texto incumple cualquier
    /// regla, no se devuelve (un PTX que podría cambiar de bits según el controlador jamás debe
    /// llegar a cargarse).
    pub(super) fn texto(&self) -> Result<String, ErrorPtx> {
        let mut s = String::from(
            "//\n// Generado por el emisor de PTX del motor (inferencia/gpu/ptx). No editar a mano:\n// `cargo run --example emitir_ptx` regenera las copias de las pruebas.\n//\n\n",
        );
        let _ = writeln!(
            s,
            ".version {}.{}\n.target {}\n.address_size 64\n",
            self.isa.mayor,
            self.isa.menor,
            self.destino.nombre()
        );
        for n in &self.nucleos {
            n.escribir(&mut s);
        }
        let fallos = contrato::revisar_texto(&s);
        if fallos.is_empty() {
            Ok(s)
        } else {
            Err(ErrorPtx::ContratoIncumplido(fallos))
        }
    }
}

impl Nucleo {
    /// Cabecera con la firma y los límites, `.reg` con la cuenta final de cada clase (por eso
    /// se escriben al cerrar), memoria compartida y cuerpo.
    fn escribir(&self, s: &mut String) {
        let _ = writeln!(s, ".visible .entry {}(", self.nombre);
        for (i, (nombre, tipo)) in self.params.iter().enumerate() {
            let coma = if i + 1 < self.params.len() { "," } else { "" };
            let _ = writeln!(
                s,
                "\t.param .{} {}_{nombre}{coma}",
                tipo.nombre(),
                self.nombre
            );
        }
        let _ = writeln!(s, ")\n.maxntid {}, 1, 1", self.limites.max_hilos);
        if let Some(n) = self.limites.min_bloques_por_sm {
            let _ = writeln!(s, ".minnctapersm {n}");
        }
        s.push_str("{\n");
        for c in Clase::TODAS {
            // `%x<0>` no es válido en PTX: se declara al menos uno.
            let _ = writeln!(
                s,
                "\t.reg {} {}<{}>;",
                c.tipo(),
                c.prefijo(),
                self.cuentas[c.indice()].max(1)
            );
        }
        for c in &self.compartidas {
            s.push_str(c);
        }
        s.push('\n');
        s.push_str(&self.cuerpo);
        s.push_str("}\n");
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn modulo_de(n: Nucleo) -> Modulo {
        Modulo {
            isa: Isa { mayor: 7, menor: 0 },
            destino: Destino::Sm80,
            nucleos: vec![n],
        }
    }

    fn nucleo() -> Nucleo {
        Nucleo::nuevo(
            "k",
            Limites {
                max_hilos: 32,
                min_bloques_por_sm: None,
            },
        )
    }

    #[test]
    fn los_metodos_tipados_emiten_siempre_con_redondeo() {
        let mut k = nucleo();
        let a = k.const_f32(1.5);
        let b = k.const_f32(-0.0);
        let s = k.suma_f32(a, b);
        let m = k.mul_f32(a, s);
        k.fma_acumular_f32(m, a, b);
        let r = k.reg(Clase::B32);
        let _ = k.s32_a_f32(r);
        let t = modulo_de(k).texto().expect("cumple el contrato");
        for l in ["add.rn.f32", "mul.rn.f32", "fma.rn.f32", "cvt.rn.f32.s32"] {
            assert!(t.contains(l), "{l}");
        }
        // Constantes por sus bits: 1,5 y -0,0 sin pasar por decimales.
        assert!(t.contains("mov.f32 %f0, 0f3FC00000") && t.contains("0f80000000"));
    }

    #[test]
    fn un_real_a_mano_sin_redondeo_no_sale_del_constructor() {
        for malo in [
            "add.f32 %f0, %f0, %f0",
            "mul.f32 %f0, %f0, %f0",
            "ex2.approx.f32 %f0, %f0",
        ] {
            let mut k = nucleo();
            let _ = k.const_f32(1.0);
            k.ins(format_args!("{malo}"));
            assert!(
                matches!(modulo_de(k).texto(), Err(ErrorPtx::ContratoIncumplido(_))),
                "{malo}"
            );
        }
    }

    #[test]
    fn registro_sin_declarar_o_etiqueta_huerfana_no_salen() {
        let mut k = nucleo();
        let e = k.etiqueta_nueva("x");
        e!(k, "bra {e}");
        assert!(modulo_de(k).texto().is_err(), "etiqueta usada y no puesta");
        let mut k = nucleo();
        k.ins(format_args!("mov.u32 %r5, 0"));
        assert!(modulo_de(k).texto().is_err(), "registro no creado");
    }

    #[test]
    fn las_etiquetas_son_unicas_y_el_texto_determinista() {
        let hacer = || {
            let mut k = nucleo();
            let a = k.etiqueta_nueva("bucle");
            let b = k.etiqueta_nueva("bucle");
            assert_ne!(a.to_string(), b.to_string());
            k.poner(&a);
            e!(k, "bra {a}");
            k.poner(&b);
            e!(k, "bra {b}");
            let _ = k.param_puntero("x");
            let _ = k.param_u32("n");
            modulo_de(k).texto().expect("válido")
        };
        let t = hacer();
        assert_eq!(t, hacer());
        assert!(t.contains(".param .u64 k_x,\n\t.param .u32 k_n\n"));
    }
}
