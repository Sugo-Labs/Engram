//! Sonda léxica de «momento de lección» (porte de `src/demand-probe.js`, parte pura de texto).
//!
//! Responde, sin ningún modelo de lenguaje, a «¿este turno contiene una lección que se
//! perderá si nadie la anota?» con doce expresiones regulares ponderadas, cada una buscada solo
//! en quien la pronuncia ([`Fuente`]), y a «¿el usuario se despide?» con una lista de marcadores.
//! Es un proxy léxico, no verdad-terreno: el recordatorio de cierre se lo presenta al agente para
//! que DECIDA, no lo captura por él.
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
//! Puerta pública: [`UMBRAL_MOMENTO`], [`Fuente`], [`Senales`], [`detectar_senales`],
//! [`detectar_cierre`], [`extracto_alrededor`], [`RADIO_EXTRACTO`].

use crate::compat_js::{
    a_minusculas, colapsar_espacios_js, rango_utf16, recortar_js, utf16_hasta_byte,
};
use crate::regex::Regex;
use std::sync::OnceLock;

/// Puntuación mínima para declarar un momento de lección (una señal fuerte o dos medias).
pub const UMBRAL_MOMENTO: u32 = 2;

/// Unidades UTF-16 a cada lado de la primera señal que se enseñan en el extracto del cierre.
pub const RADIO_EXTRACTO: usize = 90;

/// Quién pronuncia una señal, y por tanto en qué texto del turno se busca. El orden de las
/// variantes es el cronológico dentro del turno: el usuario habla antes de que el asistente responda.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fuente {
    /// El mensaje del usuario del turno.
    Usuario,
    /// La prosa de las respuestas del asistente.
    Asistente,
}

/// Resultado de buscar señales en un turno.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Senales {
    /// Suma de los pesos de las señales presentes (cada una cuenta UNA vez por turno).
    pub puntuacion: u32,
    /// Etiquetas de las señales presentes, en el orden de la tabla.
    pub etiquetas: Vec<&'static str>,
    /// Primera señal en orden cronológico: su texto y su índice en él, en unidades UTF-16;
    /// `None` si no hay.
    pub primera: Option<(Fuente, usize)>,
}

/// Una señal: su expresión (sin anclar, insensible a mayúsculas), su peso y su etiqueta.
struct Senal {
    expresion: Regex,
    peso: u32,
    etiqueta: &'static str,
    fuente: Fuente,
}

/// Tabla de señales. Peso 2 (basta una): diagnóstico de causa, gotcha o antipatrón explícito,
/// corrección del usuario, prohibición aprendida. Peso 1 (hacen falta dos): sorpresa, truco,
/// decisión, aviso. El orden fija el de las etiquetas del recordatorio. La corrección y la
/// prohibición son frases del usuario; el resto, del asistente: en boca del otro son recitado
/// (citan reglas y diagnósticos ajenos) y dispararían la captura sin lección nueva.
const TABLA: [(&str, u32, &str, Fuente); 12] = [
    (
        r"causa\s+ra[ií]z|root\s+cause",
        2,
        "causa-raíz",
        Fuente::Asistente,
    ),
    (
        r"el\s+(?:problema|fallo|bug|error)\s+(?:era|estaba|ven[ií]a)",
        2,
        "diagnóstico",
        Fuente::Asistente,
    ),
    (r"\bgotcha\b", 2, "gotcha", Fuente::Asistente),
    (r"antipatr[oó]n", 2, "antipatrón", Fuente::Asistente),
    (
        r"\bla\s+lecci[oó]n\b|lecci[oó]n\s+(?:transversal|aprendida)|\baprendizaje\s*:",
        2,
        "lección-explícita",
        Fuente::Asistente,
    ),
    (
        // Tras una negación («no está mal») no hay corrección.
        r"te\s+(?:has\s+)?equivoca|no\s+era\s+eso|eso\s+no\s+es\s+as[ií]|(?<!\bno\s+)est[áa]s?\s+mal\b",
        2,
        "corrección-usuario",
        Fuente::Usuario,
    ),
    (
        r"nunca\s+m[aá]s\b|no\s+vuelvas?\s+a\b|no\s+se\s+te\s+ocurra",
        2,
        "prohibición",
        Fuente::Usuario,
    ),
    (
        r"\bojo\b|cuidado\s+con|\btrampa\b",
        1,
        "aviso",
        Fuente::Asistente,
    ),
    (
        r"resulta\s+que|en\s+realidad\s+(?:era|es|no)|sorpresa\b|curios(?:o|amente)\b",
        1,
        "sorpresa",
        Fuente::Asistente,
    ),
    (
        r"el\s+truco\s+(?:es|era)|hab[ií]a\s+que\b|\bworkaround\b",
        1,
        "truco",
        Fuente::Asistente,
    ),
    (
        r"\bdescartad[oa]\b|\bdecidid[oa]\b|queda\s+en\b",
        1,
        "decisión",
        Fuente::Asistente,
    ),
    (
        r"no\s+(?:está\s+)?documentad[oa]|doc(?:umentaci[oó]n)?\s+(?:miente|stale|obsoleta)",
        1,
        "doc-falsa",
        Fuente::Asistente,
    ),
];

/// Señales compiladas una sola vez por proceso (el demonio reutilizará el hook).
fn senales() -> &'static [Senal] {
    static COMPILADAS: OnceLock<Vec<Senal>> = OnceLock::new();
    COMPILADAS.get_or_init(|| {
        TABLA
            .iter()
            .filter_map(|(patron, peso, etiqueta, fuente)| {
                Regex::nueva(patron, "i").ok().map(|expresion| Senal {
                    expresion,
                    peso: *peso,
                    etiqueta,
                    fuente: *fuente,
                })
            })
            .collect()
    })
}

/// Busca señales de momento de lección en un turno (`detectLearningSignals`): cada una solo en
/// el texto de su [`Fuente`].
///
/// Texto vacío no tiene señales. Cada señal puntúa UNA vez aunque aparezca varias: lo que
/// se mide es qué clases de marcador hay, no cuántas veces se repiten.
pub fn detectar_senales(usuario: &str, asistente: &str) -> Senales {
    let mut resultado = Senales::default();
    for senal in senales() {
        let texto = match senal.fuente {
            Fuente::Usuario => usuario,
            Fuente::Asistente => asistente,
        };
        if texto.is_empty() {
            continue;
        }
        let Ok(Some(coincidencia)) = senal.expresion.buscar(texto) else {
            continue;
        };
        resultado.puntuacion += senal.peso;
        resultado.etiquetas.push(senal.etiqueta);
        let aqui = (senal.fuente, utf16_hasta_byte(texto, coincidencia.inicio()));
        resultado.primera = Some(resultado.primera.map_or(aqui, |previa| previa.min(aqui)));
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

    /// Señales de una prosa del asistente, sin mensaje del usuario.
    fn del_asistente(texto: &str) -> Senales {
        detectar_senales("", texto)
    }

    #[test]
    fn puntua_y_etiqueta_como_la_tabla() {
        let s = del_asistente("La causa raíz era un typo. Cuidado con esto, es una trampa.");
        assert_eq!(s.puntuacion, 3);
        assert_eq!(s.etiquetas, vec!["causa-raíz", "aviso"]);
        assert_eq!(s.primera, Some((Fuente::Asistente, 3)));
        assert_eq!(del_asistente(""), Senales::default());
        assert_eq!(del_asistente("hola qué tal").puntuacion, 0);
        // Plegado de la bandera `i`: la vocal acentuada en mayúscula casa con su minúscula.
        assert_eq!(del_asistente("CAUSA RAÍZ").puntuacion, 2);
        // `\b` es solo ASCII: «ojo» pegado a una vocal acentuada sigue siendo palabra suelta.
        assert_eq!(del_asistente("¡ojo!").etiquetas, vec!["aviso"]);
    }

    #[test]
    fn cada_senal_se_busca_solo_en_su_fuente() {
        for frase in ["no era eso, el precio va sin IVA", "nunca más toques eso"] {
            assert_eq!(detectar_senales(frase, "").puntuacion, 2, "{frase}");
            assert_eq!(del_asistente(frase), Senales::default(), "{frase}");
        }
        for frase in ["la causa raíz era el cierre", "ojo, el antipatrón"] {
            assert_eq!(detectar_senales(frase, ""), Senales::default(), "{frase}");
        }
    }

    #[test]
    fn estar_mal_solo_es_correccion_sin_negacion() {
        for negada in [
            "no está mal",
            "No estás mal encaminado",
            "no estaría mal revisarlo",
            "eso no  esta mal",
        ] {
            assert_eq!(detectar_senales(negada, ""), Senales::default(), "{negada}");
        }
        for correccion in [
            "está mal",
            "Estás mal, es otro fichero",
            "eso está mal",
            "no, está mal",
            "el casino está mal pintado",
        ] {
            assert_eq!(
                detectar_senales(correccion, "").etiquetas,
                vec!["corrección-usuario"],
                "{correccion}"
            );
        }
    }

    #[test]
    fn la_primera_senal_es_la_del_usuario_aunque_su_indice_sea_mayor() {
        let s = detectar_senales("vale, pero no era eso", "La causa raíz");
        assert_eq!(s.etiquetas, vec!["causa-raíz", "corrección-usuario"]);
        assert_eq!(s.primera, Some((Fuente::Usuario, 11)));
    }

    #[test]
    fn el_indice_cuenta_unidades_utf16() {
        // Un emoji antes de la señal ocupa 2 unidades; el índice no son bytes ni caracteres.
        let s = del_asistente("😀 antipatrón");
        assert_eq!(s.primera, Some((Fuente::Asistente, 3)));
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
