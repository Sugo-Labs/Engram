//! Sonda léxica de «momento de lección» (porte de `src/demand-probe.js`, parte pura de texto).
//!
//! Responde, sin ningún modelo de lenguaje, a «¿esta prosa contiene una lección que se
//! perderá si nadie la anota?» con doce expresiones regulares ponderadas, y a «¿el usuario
//! se despide?» con una lista de marcadores. Es un proxy léxico, no verdad-terreno: el
//! recordatorio de cierre se lo presenta al agente para que DECIDA, no lo captura por él.
//!
//! Las doce expresiones usan el motor propio de `motor::regex` (semántica de JavaScript sin
//! bandera `u`: `\b`, `\w` y las clases solo ASCII, plegado de mayúsculas de la bandera `i`),
//! porque la coincidencia debe ser exactamente la de Node: una señal de más o de menos cambia
//! si el cierre bloquea el turno.
//!
//! Dos divergencias asumidas, ambas fail-safe: (1) un patrón que no compilase o que agotase
//! su presupuesto de pasos cuenta como «sin coincidencia» (los doce son constantes probadas y
//! ninguno es catastrófico; es defensa, no un camino real) y (2) el índice de la primera
//! señal se devuelve en unidades UTF-16 como el `index` de JavaScript, convertido desde los
//! bytes del motor.
//!
//! Puerta pública: [`UMBRAL_MOMENTO`], [`Senales`], [`detectar_senales`], [`detectar_cierre`],
//! [`extracto_alrededor`], [`RADIO_EXTRACTO`].

use crate::compat_js::{
    a_minusculas, colapsar_espacios_js, rango_utf16, recortar_js, utf16_hasta_byte,
};
use crate::regex::Regex;
use std::sync::OnceLock;

/// Puntuación mínima para declarar un momento de lección (una señal fuerte o dos medias).
pub const UMBRAL_MOMENTO: u32 = 2;

/// Unidades UTF-16 a cada lado de la primera señal que se enseñan en el extracto del cierre.
pub const RADIO_EXTRACTO: usize = 90;

/// Resultado de buscar señales en una prosa.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Senales {
    /// Suma de los pesos de las señales presentes (cada una cuenta UNA vez por turno).
    pub puntuacion: u32,
    /// Etiquetas de las señales presentes, en el orden de la tabla.
    pub etiquetas: Vec<&'static str>,
    /// Índice, en unidades UTF-16, de la coincidencia que empieza antes; `None` si no hay.
    pub primer_indice: Option<usize>,
}

/// Una señal: su expresión (sin anclar, insensible a mayúsculas), su peso y su etiqueta.
struct Senal {
    expresion: Regex,
    peso: u32,
    etiqueta: &'static str,
}

/// Tabla de señales. Peso 2 (basta una): diagnóstico de causa, gotcha o antipatrón explícito,
/// corrección del usuario, prohibición aprendida. Peso 1 (hacen falta dos): sorpresa, truco,
/// decisión, aviso. El orden fija el de las etiquetas del recordatorio.
const TABLA: [(&str, u32, &str); 12] = [
    (r"causa\s+ra[ií]z|root\s+cause", 2, "causa-raíz"),
    (
        r"el\s+(?:problema|fallo|bug|error)\s+(?:era|estaba|ven[ií]a)",
        2,
        "diagnóstico",
    ),
    (r"\bgotcha\b", 2, "gotcha"),
    (r"antipatr[oó]n", 2, "antipatrón"),
    (
        r"\bla\s+lecci[oó]n\b|lecci[oó]n\s+(?:transversal|aprendida)|\baprendizaje\s*:",
        2,
        "lección-explícita",
    ),
    (
        r"te\s+(?:has\s+)?equivoca|no\s+era\s+eso|eso\s+no\s+es\s+as[ií]|est[áa]s?\s+mal\b",
        2,
        "corrección-usuario",
    ),
    (
        r"nunca\s+m[aá]s\b|no\s+vuelvas?\s+a\b|no\s+se\s+te\s+ocurra",
        2,
        "prohibición",
    ),
    (r"\bojo\b|cuidado\s+con|\btrampa\b", 1, "aviso"),
    (
        r"resulta\s+que|en\s+realidad\s+(?:era|es|no)|sorpresa\b|curios(?:o|amente)\b",
        1,
        "sorpresa",
    ),
    (
        r"el\s+truco\s+(?:es|era)|hab[ií]a\s+que\b|\bworkaround\b",
        1,
        "truco",
    ),
    (
        r"\bdescartad[oa]\b|\bdecidid[oa]\b|queda\s+en\b",
        1,
        "decisión",
    ),
    (
        r"no\s+(?:está\s+)?documentad[oa]|doc(?:umentaci[oó]n)?\s+(?:miente|stale|obsoleta)",
        1,
        "doc-falsa",
    ),
];

/// Señales compiladas una sola vez por proceso (el demonio reutilizará el hook).
fn senales() -> &'static [Senal] {
    static COMPILADAS: OnceLock<Vec<Senal>> = OnceLock::new();
    COMPILADAS.get_or_init(|| {
        TABLA
            .iter()
            .filter_map(|(patron, peso, etiqueta)| {
                Regex::nueva(patron, "i").ok().map(|expresion| Senal {
                    expresion,
                    peso: *peso,
                    etiqueta,
                })
            })
            .collect()
    })
}

/// Busca señales de momento de lección en la prosa de un turno (`detectLearningSignals`).
///
/// Texto vacío no tiene señales. Cada señal puntúa UNA vez aunque aparezca varias: lo que
/// se mide es qué clases de marcador hay, no cuántas veces se repiten.
pub fn detectar_senales(texto: &str) -> Senales {
    let mut resultado = Senales::default();
    if texto.is_empty() {
        return resultado;
    }
    for senal in senales() {
        let Ok(Some(coincidencia)) = senal.expresion.buscar(texto) else {
            continue;
        };
        resultado.puntuacion += senal.peso;
        resultado.etiquetas.push(senal.etiqueta);
        let indice = utf16_hasta_byte(texto, coincidencia.inicio());
        resultado.primer_indice = Some(
            resultado
                .primer_indice
                .map_or(indice, |previo| previo.min(indice)),
        );
    }
    resultado
}

/// Marcadores léxicos de que el USUARIO cierra la sesión (sin tildes y con ellas).
const MARCADORES_CIERRE: [&str; 19] = [
    "cerramos",
    "cerrar la sesion",
    "cerrar la sesión",
    "cierro por hoy",
    "lo dejamos",
    "lo dejo aqui",
    "lo dejo aquí",
    "hasta mañana",
    "hasta manana",
    "hasta luego",
    "buenas noches",
    "nos vemos",
    "fin de sesion",
    "fin de sesión",
    "terminamos por hoy",
    "dejémoslo",
    "dejemoslo",
    "cerrar sesion",
    "cerrar sesión",
];

/// ¿El texto (prompt del usuario) señala cierre de sesión? Conservador: solo marcadores
/// claros de despedida. Pasa a minúsculas como `toLowerCase` de JavaScript.
pub fn detectar_cierre(texto: &str) -> bool {
    if texto.is_empty() {
        return false;
    }
    let minusculas = a_minusculas(texto);
    MARCADORES_CIERRE.iter().any(|m| minusculas.contains(m))
}

/// Fragmento legible alrededor de la primera señal (`excerptAround`): `radio` unidades UTF-16
/// a cada lado, con los espacios colapsados y recortados y una elipsis donde se haya cortado.
///
/// D-6: un límite que cae entre las dos mitades de un emoji retrocede una unidad (ver
/// [`crate::compat_js::utf16`]); Node dejaría un sustituto suelto. La elipsis refleja el
/// corte REAL, de modo que con ese retroceso nunca promete texto que sí se ha incluido.
pub fn extracto_alrededor(texto: &str, indice: usize, radio: usize) -> String {
    let rango = rango_utf16(texto, indice.saturating_sub(radio), indice + radio);
    let (empieza_tras_el_inicio, acaba_antes_del_final) =
        (rango.start > 0, rango.end < texto.len());
    let corte = colapsar_espacios_js(&texto[rango]);
    format!(
        "{}{}{}",
        if empieza_tras_el_inicio { "…" } else { "" },
        recortar_js(&corte),
        if acaba_antes_del_final { "…" } else { "" }
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn las_doce_senales_compilan() {
        assert_eq!(senales().len(), TABLA.len());
    }

    #[test]
    fn puntua_y_etiqueta_como_la_tabla() {
        let s = detectar_senales("La causa raíz era un typo. Cuidado con esto, es una trampa.");
        assert_eq!(s.puntuacion, 3);
        assert_eq!(s.etiquetas, vec!["causa-raíz", "aviso"]);
        assert_eq!(s.primer_indice, Some(3));
        assert_eq!(detectar_senales(""), Senales::default());
        assert_eq!(detectar_senales("hola qué tal").puntuacion, 0);
        // Plegado de la bandera `i`: la vocal acentuada en mayúscula casa con su minúscula.
        assert_eq!(detectar_senales("CAUSA RAÍZ").puntuacion, 2);
        // `\b` es solo ASCII: «ojo» pegado a una vocal acentuada sigue siendo palabra suelta.
        assert_eq!(detectar_senales("¡ojo!").etiquetas, vec!["aviso"]);
    }

    #[test]
    fn el_indice_cuenta_unidades_utf16() {
        // Un emoji antes de la señal ocupa 2 unidades; el índice no son bytes ni caracteres.
        let s = detectar_senales("😀 antipatrón");
        assert_eq!(s.primer_indice, Some(3));
    }

    #[test]
    fn cierre_de_sesion() {
        assert!(detectar_cierre("Vale, HASTA MAÑANA"));
        assert!(detectar_cierre("dejémoslo aquí"));
        assert!(!detectar_cierre("seguimos"));
        assert!(!detectar_cierre(""));
    }

    #[test]
    fn extracto_con_elipsis_y_colapso() {
        let largo = format!("{}X{}", "a ".repeat(100), " b\n\n c".repeat(40));
        let e = extracto_alrededor(&largo, 200, RADIO_EXTRACTO);
        assert!(e.starts_with('…') && e.ends_with('…'));
        assert!(!e.contains("  ") && !e.contains('\n'));
        // Sin recorte por ningún lado no hay elipsis y se recortan los bordes.
        assert_eq!(extracto_alrededor("  hola  mundo ", 3, 90), "hola mundo");
    }

    #[test]
    fn extracto_d6_no_parte_parejas() {
        // El final cae entre las mitades de la pareja: el emoji queda fuera.
        let texto = format!("{}😀 fin", "x".repeat(10));
        let e = extracto_alrededor(&texto, 0, 11);
        assert_eq!(e, format!("{}…", "x".repeat(10)));
        // El inicio cae entre las mitades: el emoji entra entero.
        let texto = format!("😀{}", "y".repeat(10));
        let e = extracto_alrededor(&texto, 11, 10);
        assert_eq!(e, format!("😀{}", "y".repeat(10)));
    }
}
