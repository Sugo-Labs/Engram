//! Lint de calidad de una captura (`remember`): porte del bloque «6ª Mesa P0.3» de
//! `indexMemory` (`src/indexer.js`).
//!
//! Por qué existe: hace SEGURA la captura en caliente sin permiso previo impidiendo los tres
//! ensuciados mecánicos del corpus (sin evidencia, trigger demasiado largo para embeberse bien,
//! lección no atómica) más el topic con coma, que no casaría nunca con el filtro exacto. NO juzga
//! el valor del contenido y corre ANTES de embeber (no malgasta inferencia). `force: true` lo salta
//! (lo decide quien llama).
//!
//! La lección tiene una BANDA BLANDA (decisión del dueño, 12/06/2026: «pedir concisión no es
//! obligar a recortar»): hasta 500 limpio, de 501 a 900 entra con aviso educativo y por encima de
//! 900 se rechaza. Las longitudes son en unidades UTF-16 sobre el texto recortado (`.trim().length`
//! de JavaScript), así que un emoji cuenta 2, como en Node.
//!
//! Puerta pública: [`revisar`], [`Lint`].

use crate::compat_js::{longitud_utf16, recortar_js};

/// Tope del trigger: se EMBEBE y pasarse diluye la señal. Visible en el crate: también acota lo que
/// llega de otros nodos (`colmena::seccion`), para que captura y recepción compartan dueño.
pub(crate) const TRIGGER_MAXIMO: usize = 150;
/// Lección ideal: por encima entra con aviso.
const LECCION_BLANDA: usize = 500;
/// Lección máxima: por encima es un compendio casi seguro y se rechaza. Visible en el crate: es el
/// tope de la lección recibida de otro nodo (la blanda recortaría Sparks legítimos de 501 a 900).
pub(crate) const LECCION_DURA: usize = 900;

/// Tope de la evidencia recibida de otro nodo. Node no lo impone en la captura local (solo exige que
/// exista), así que el dueño lo declara aquí junto a los demás: sirve para acotar lo ajeno, no para
/// rechazar capturas propias.
pub(crate) const EVIDENCIA_MAXIMA: usize = 1_000;

/// Resultado del lint: los errores rechazan la captura; los avisos viajan con la confirmación.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lint {
    /// Motivos de rechazo, en el orden de Node (evidence, trigger, lesson, topic).
    pub errores: Vec<String>,
    /// Avisos de la banda blanda de la lección.
    pub avisos: Vec<String>,
}

/// Revisa una captura. `topic` es el ya normalizado (la coma sobrevive a la normalización).
pub fn revisar(trigger: &str, lesson: &str, evidence: Option<&str>, topic: Option<&str>) -> Lint {
    let mut lint = Lint::default();
    let trig = longitud_utf16(recortar_js(trigger));
    let less = longitud_utf16(recortar_js(lesson));
    let evid = recortar_js(evidence.unwrap_or(""));
    let top = recortar_js(topic.unwrap_or(""));
    if evid.is_empty() {
        lint.errores.push(
            "evidence es obligatorio: sin evidencia documentada no entra (adn-002).".to_string(),
        );
    }
    if trig > TRIGGER_MAXIMO {
        lint.errores.push(format!(
            "trigger tiene {trig} chars > {TRIGGER_MAXIMO}: el trigger se EMBEBE y pasarse diluye la señal (adn-019)."
        ));
    }
    if less > LECCION_DURA {
        lint.errores.push(format!(
            "lesson tiene {less} chars > {LECCION_DURA}: compendio casi seguro; trocea POR DISPARADOR en eslabones hermanos (adn-019/adn-029) o force:true si es una lección de una pieza."
        ));
    } else if less > LECCION_BLANDA {
        lint.avisos.push(format!(
            "lesson de {less} chars (> {LECCION_BLANDA} ideal): entra igual — revisa si son VARIAS ideas (trocea por disparador, no por longitud: cada eslabón con su propia situación-llave) o hay verbosidad que destilar; si es una lección de una pieza, está bien así (adn-019)."
        ));
    }
    // Un spark = UN topic exacto: el filtro `topic` y el refuerzo casan por igualdad estricta y
    // una lista «a, b» no casaría nunca (higiene del 10/06/2026, un lote entró con comas).
    if top.contains(',') {
        lint.errores.push(format!(
            "topic «{top}» contiene coma: un spark = UN topic exacto (kebab-case) — el filtro y el boost por topic son match exacto y las listas no casan nunca. Elige uno."
        ));
    }
    lint
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn limpio_sin_errores_ni_avisos() {
        assert_eq!(revisar("t", "l", Some("e"), Some("a")), Lint::default());
    }

    #[test]
    fn bandas_y_orden_de_los_errores() {
        let largo = "x".repeat(151);
        let l = revisar(&largo, &"y".repeat(901), Some("  "), Some("a,b"));
        assert_eq!(l.errores.len(), 4);
        assert!(l.errores[0].starts_with("evidence es obligatorio"));
        assert!(l.errores[1].starts_with("trigger tiene 151 chars"));
        assert!(l.errores[2].starts_with("lesson tiene 901 chars > 900"));
        assert!(l.errores[3].starts_with("topic «a,b» contiene coma"));
        let aviso = revisar("t", &"y".repeat(501), Some("e"), None);
        assert!(aviso.errores.is_empty());
        assert!(aviso.avisos[0].starts_with("lesson de 501 chars (> 500 ideal)"));
        // Justo en los límites no salta nada; los emojis cuentan dos unidades UTF-16.
        assert_eq!(
            revisar(&"x".repeat(150), &"y".repeat(500), Some("e"), None),
            Lint::default()
        );
        assert!(revisar(&"😀".repeat(76), "l", Some("e"), None).errores[0]
            .starts_with("trigger tiene 152 chars"));
    }
}
