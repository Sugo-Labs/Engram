//! Coste ESTÁTICO en tokens del arranque de sesión (porte de `bin/boot-cost.js`): lo que cuesta
//! abrir una sesión con Engram medido desde la fuente, sin transcript y por canal.
//!
//! - Reflejos (PUSH): el bloque que inyecta el hook de arranque en CADA sesión; fijo.
//! - Preferencias: la capa base más el índice de las demás, se pagan cada sesión y varían por
//!   máquina. Las capas con nombre se cargan bajo demanda y se miden aparte ([`CapaMedida`]), solo
//!   si hay alguna.
//! - Referencia (PULL): el genoma de referencia; solo bajo demanda.
//!
//! El corpus de memorias NO se paga al arrancar. Tokens = bytes entre 4 (la heurística de
//! [`super::coste`]); los «bytes» son unidades UTF-16 como el `text.length` de Node. Este módulo
//! es el dueño de la MEDICIÓN y de su presentación (texto y JSON); abrir la base y analizar
//! argumentos es de [`super::coste_consola`].
//!
//! Puerta pública: [`Canal`], [`Arranque`], [`medir`], [`texto`], [`json`].

use super::coste::tokens;
use crate::adn::compositor::{render_bloque, Seleccion};
use crate::adn::{Adn, Clase};
use crate::almacen::preferencias::{nombre_visible, Conjunto};
use crate::colores::Paleta;
use crate::compat_js::{longitud_utf16, rellenar_der_js, rellenar_izq_js};
use crate::formato::preferencias::{render_base_e_indice, render_capa};
use crate::json::{objeto, Valor};

/// Un canal medido.
pub struct Canal {
    /// Nombre en la tabla.
    pub etiqueta: String,
    /// Cuándo se paga.
    pub se_paga: &'static str,
    /// Tamaño en unidades UTF-16.
    pub bytes: u64,
    /// Tokens estimados.
    pub tokens: u64,
}

/// Tamaño de una capa de preferencias (la base incluida) tal como la entrega `get_preferences`.
pub struct CapaMedida {
    /// Nombre (`base` para la implícita).
    pub nombre: String,
    /// Entradas que tiene.
    pub entradas: usize,
    /// Tamaño en unidades UTF-16.
    pub bytes: u64,
    /// Tokens estimados.
    pub tokens: u64,
}

/// Lo medido: tres canales y los totales.
pub struct Arranque {
    /// Versión del genoma.
    pub version: String,
    /// Reflejos del genoma.
    pub reflejos: usize,
    /// Sparks de referencia.
    pub referencia_n: usize,
    /// Preferencias leídas (todas las capas).
    pub preferencias: usize,
    /// Base y capas con su tamaño. Vacío si no hay ninguna capa en el registro: sin capas la
    /// base es todo lo que hay y el canal de preferencias ya la mide.
    pub capas: Vec<CapaMedida>,
    /// Reflejos, preferencias y referencia, en ese orden.
    pub canales: [Canal; 3],
    /// Fallo al leer las preferencias (se informa, no aborta).
    pub error_preferencias: Option<String>,
}

impl Arranque {
    /// Suelo universal: solo los reflejos.
    fn suelo(&self) -> u64 {
        self.canales[0].tokens
    }
    /// Arranque real de esta máquina: reflejos y preferencias.
    fn por_sesion(&self) -> u64 {
        self.canales[0].tokens + self.canales[1].tokens
    }
    /// Con la referencia por PULL.
    fn con_referencia(&self) -> u64 {
        self.por_sesion() + self.canales[2].tokens
    }
}

/// El bloque de preferencias que viaja en cada arranque: el render de `get_preferences` (base más
/// índice), o vacío si no hay ninguna preferencia ni capa (el render vacío del tool es un mensaje
/// que NO se inyecta).
fn bloque_preferencias(conjunto: &Conjunto) -> String {
    if conjunto.entradas.is_empty() && conjunto.capas.is_empty() {
        String::new()
    } else {
        render_base_e_indice(conjunto)
    }
}

/// Base y capas medidas, o nada si el registro no tiene capas.
fn medir_capas(conjunto: &Conjunto) -> Vec<CapaMedida> {
    if conjunto.capas.is_empty() {
        return Vec::new();
    }
    let mut nombres = vec![None];
    nombres.extend(conjunto.capas.iter().map(|c| Some(c.nombre.clone())));
    nombres
        .into_iter()
        .map(|capa| {
            let bytes = longitud_utf16(&render_capa(conjunto, capa.as_ref())) as u64;
            CapaMedida {
                nombre: nombre_visible(capa.as_ref()).to_owned(),
                entradas: conjunto.entradas.iter().filter(|e| e.capa == capa).count(),
                bytes,
                tokens: tokens(bytes) as u64,
            }
        })
        .collect()
}

fn canal(etiqueta: String, se_paga: &'static str, texto: &str) -> Canal {
    let bytes = longitud_utf16(texto) as u64;
    // `tokens` devuelve un entero ya redondeado como `f64`; la conversión no pierde nada.
    Canal {
        etiqueta,
        se_paga,
        bytes,
        tokens: tokens(bytes) as u64,
    }
}

/// Mide el arranque del genoma `adn` con el conjunto de preferencias `conjunto` (leído por quien
/// llama).
pub fn medir(adn: &Adn, conjunto: &Conjunto, error_preferencias: Option<String>) -> Arranque {
    let reflejos = adn.conjunto().filter(|s| s.clase == Clase::Reflejo).count();
    let total = adn.conjunto().count();
    Arranque {
        version: adn.version.clone(),
        reflejos,
        referencia_n: total - reflejos,
        preferencias: conjunto.entradas.len(),
        capas: medir_capas(conjunto),
        canales: [
            canal(
                "Reflejos (PUSH)".to_owned(),
                "cada sesión · FIJO",
                &render_bloque(adn, Seleccion::Reflejos),
            ),
            canal(
                format!(
                    "Preferencias ({})",
                    conjunto
                        .entradas
                        .iter()
                        .filter(|e| e.capa.is_none())
                        .count()
                ),
                "cada sesión · variable",
                &bloque_preferencias(conjunto),
            ),
            canal(
                "Referencia (PULL)".to_owned(),
                "bajo demanda (get_adn)",
                &render_bloque(adn, Seleccion::Referencia),
            ),
        ],
        error_preferencias,
    }
}

/// Agrupa dígitos con punto de millar, sin depender de ninguna configuración regional.
fn miles(n: u64) -> String {
    let d = n.to_string();
    let mut s = String::new();
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            s.push('.');
        }
        s.push(c);
    }
    s
}

/// La tabla humana, tal como la pasa Node a `console.log`: acaba en salto de línea y quien
/// imprime añade otro.
pub fn texto(a: &Arranque, p: &Paleta) -> String {
    let cabeza = "═".repeat(75);
    let mut o: Vec<String> = vec![
        String::new(),
        format!("{}{cabeza}{}", p.bold, p.reset),
        format!(
            "{}  SUGO Engram — coste de tokens del ARRANQUE de sesión{}",
            p.bold, p.reset
        ),
        format!("{}{cabeza}{}", p.bold, p.reset),
        format!(
            "{}  ADN v{} · {} reflejos · {} referencia · {} preferencias{}",
            p.dim, a.version, a.reflejos, a.referencia_n, a.preferencias, p.reset
        ),
        String::new(),
    ];
    o.push(format!(
        "  {} {} {}  {}",
        rellenar_der_js("CANAL", 24),
        rellenar_der_js("se paga", 24),
        rellenar_izq_js("bytes", 10),
        rellenar_izq_js("~tokens", 7)
    ));
    let raya = "─".repeat(71);
    o.push(format!("  {raya}"));
    for c in &a.canales {
        o.push(format!(
            "  {}{}{} {} {} B  {}{}{} tok",
            p.cyan,
            rellenar_der_js(&c.etiqueta, 24),
            p.reset,
            rellenar_der_js(c.se_paga, 24),
            rellenar_izq_js(&miles(c.bytes), 8),
            p.bold,
            rellenar_izq_js(&miles(c.tokens), 7),
            p.reset
        ));
    }
    o.push(format!("  {raya}"));
    o.push(String::new());
    let fila = |texto: &str, valor: u64| {
        format!(
            "  {}▸{} {texto} {}{} tok{}",
            p.green,
            p.reset,
            p.bold,
            miles(valor),
            p.reset
        )
    };
    o.push(fila(
        "Suelo universal de arranque (solo reflejos, idéntico en todo cliente):",
        a.suelo(),
    ));
    o.push(fila(
        "Arranque real de ESTA máquina (reflejos + preferencias):             ",
        a.por_sesion(),
    ));
    o.push(fila(
        "Si además se tira la referencia (PULL, 1ª vez/día):                   ",
        a.con_referencia(),
    ));
    o.push(String::new());
    if !a.capas.is_empty() {
        o.push(
            "  Preferencias por capa (la base se paga cada sesión; las demás, al cargarlas):"
                .to_owned(),
        );
        for c in &a.capas {
            o.push(format!(
                "    {} {} {} B  {} tok",
                rellenar_der_js(&c.nombre, 16),
                rellenar_izq_js(&format!("{} entradas", c.entradas), 12),
                rellenar_izq_js(&miles(c.bytes), 8),
                rellenar_izq_js(&miles(c.tokens), 7)
            ));
        }
        o.push(String::new());
    }
    for linea in [
        "  tokens ≈ bytes/4 (heurística es/en; el conteo exacto depende del tokenizador del cliente).",
        "  El CORPUS de memorias NO se paga al boot (PULL on-demand). La competencia PUSH",
        "  (resúmenes/memorias pre-inyectadas) paga corpus en CADA arranque.",
    ] {
        o.push(format!("{}{linea}{}", p.dim, p.reset));
    }
    if let Some(e) = &a.error_preferencias {
        o.push(format!(
            "{}  ⚠ preferencias no leídas: {e}{}",
            p.yellow, p.reset
        ));
    }
    // El último elemento vacío es el salto final del texto de Node; `console.log` añade el suyo.
    o.push(String::new());
    o.join("\n")
}

fn num(n: u64) -> Valor {
    Valor::Numero(n as f64)
}

fn canal_json(c: &Canal) -> Valor {
    objeto([
        ("label", Valor::Texto(c.etiqueta.clone())),
        ("paid", Valor::Texto(c.se_paga.to_owned())),
        ("bytes", num(c.bytes)),
        ("tokens", num(c.tokens)),
    ])
}

/// El JSON de máquina (mismas claves y orden que `boot-cost --json`).
pub fn json(a: &Arranque) -> Valor {
    let mut v = objeto([
        ("adnVersion", Valor::Texto(a.version.clone())),
        (
            "counts",
            objeto([
                ("reflex", num(a.reflejos as u64)),
                ("reference", num(a.referencia_n as u64)),
                ("preferences", num(a.preferencias as u64)),
            ]),
        ),
        (
            "channels",
            objeto([
                ("reflex", canal_json(&a.canales[0])),
                ("preferences", canal_json(&a.canales[1])),
                ("reference", canal_json(&a.canales[2])),
            ]),
        ),
        (
            "totals",
            objeto([
                ("floorUniversal", num(a.suelo())),
                ("perSessionThisMachine", num(a.por_sesion())),
                ("withReferencePull", num(a.con_referencia())),
            ]),
        ),
        ("heuristic", Valor::Texto("tokens ≈ bytes/4".to_owned())),
        (
            "prefsError",
            a.error_preferencias
                .clone()
                .map_or(Valor::Nulo, Valor::Texto),
        ),
    ]);
    // Solo con capas: sin ellas la salida es la de siempre, clave por clave.
    if let (false, Valor::Objeto(o)) = (a.capas.is_empty(), &mut v) {
        let capas = a
            .capas
            .iter()
            .map(|c| {
                objeto([
                    ("layer", Valor::Texto(c.nombre.clone())),
                    ("entries", num(c.entradas as u64)),
                    ("bytes", num(c.bytes)),
                    ("tokens", num(c.tokens)),
                ])
            })
            .collect();
        o.insertar("layers", Valor::Lista(capas));
    }
    v
}

#[cfg(test)]
mod pruebas_capas {
    use super::*;
    use crate::formato::preferencias::pruebas::{capa_de, conjunto_con, conjunto_en_capas};

    #[test]
    fn sin_capas_no_se_desglosa_nada() {
        let c = conjunto_con(&[(1, "t", "l")]);
        assert!(medir_capas(&c).is_empty());
        assert!(!bloque_preferencias(&c).is_empty());
        assert!(bloque_preferencias(&conjunto_con(&[])).is_empty());
    }

    #[test]
    fn con_capas_cuenta_entradas_y_tamano_de_la_base_y_de_cada_una() {
        let c = conjunto_en_capas(
            vec![capa_de("rust", "vas a escribir Rust", &["*.rs"])],
            &[
                (1, None, None, "t", "l"),
                (2, Some("rust"), None, "t2", "regla de rust"),
                (3, Some("rust"), None, "t3", "otra regla"),
            ],
        );
        let m = medir_capas(&c);
        let vistas: Vec<(&str, usize)> =
            m.iter().map(|x| (x.nombre.as_str(), x.entradas)).collect();
        assert_eq!(vistas, vec![("base", 1), ("rust", 2)]);
        assert!(m.iter().all(|x| x.bytes > 0 && x.tokens > 0));
        // Lo que se paga al arrancar es la base más el índice, no la capa con nombre.
        assert!(bloque_preferencias(&c).contains("Capas bajo demanda"));
        assert!(!bloque_preferencias(&c).contains("regla de rust"));
    }
}
