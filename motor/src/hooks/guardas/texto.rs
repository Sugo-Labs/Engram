//! Lo que las guardas le dicen al cliente: el texto del frenazo y la forma de la denegación.
//!
//! Único dueño de ambos. El texto es una orden para el modelo (qué fichero, qué capas faltan y qué
//! hacer), no un mensaje para una persona. La forma es la del contrato de `PreToolUse` de Claude
//! Code: `hookSpecificOutput` con `permissionDecision: "deny"` y su `permissionDecisionReason`.
//!
//! Puerta pública: [`frenazo`], [`turno_repetido`], [`denegacion`].

use crate::almacen::capas::NombreDeCapa;
use crate::json::{escribir, objeto, Valor};

/// Caracteres de la ruta que se citan en el motivo: la ruta es del propio modelo y no hace falta
/// entera; acotarla mantiene el mensaje corto aunque la entrada sea enorme.
const RUTA_MAX: usize = 200;

fn cita(ruta: &str) -> String {
    let mut c: String = ruta.chars().take(RUTA_MAX).collect();
    if ruta.chars().nth(RUTA_MAX).is_some() {
        c.push('…');
    }
    c
}

/// Motivo de la denegación de una escritura: qué fichero, qué capa o capas faltan y la orden de
/// cargarlas, repasar lo que iba a escribirse y repetir solo lo denegado. Dice que basta una carga:
/// con varias escrituras en paralelo, todas vuelven denegadas a la vez. `faltan` no puede ir vacío.
pub fn frenazo(ruta: &str, faltan: &[NombreDeCapa]) -> String {
    let nombres: Vec<String> = faltan
        .iter()
        .map(|c| format!("«{}»", c.como_texto()))
        .collect();
    let llamadas: Vec<String> = faltan
        .iter()
        .map(|c| format!("get_preferences(capa: \"{}\")", c.como_texto()))
        .collect();
    let (sustantivo, verbo, orden) = if faltan.len() == 1 {
        ("la capa de preferencias", "no la has cargado", "Cárgala")
    } else {
        (
            "las capas de preferencias",
            "no las has cargado",
            "Cárgalas",
        )
    };
    format!(
        "Engram: vas a escribir «{}», que delata {sustantivo} {} y {verbo} en este contexto. \
         {orden} una sola vez con {}, repasa con sus reglas lo que ibas a escribir y repite solo \
         las escrituras denegadas. \
         Cada peón carga las suyas.",
        cita(ruta),
        nombres.join(", "),
        llamadas.join(" y "),
    )
}

/// Motivo de la denegación de una confirmación hecha en el mismo turno que la propuesta.
pub fn turno_repetido() -> String {
    "Engram: has propuesto este cambio de preferencias en este mismo turno y no se puede confirmar \
     en él. Enseña la propuesta al usuario tal cual, espera su respuesta y confirma en el turno \
     siguiente."
        .to_string()
}

/// Salida de `PreToolUse` que deniega la herramienta con ese motivo.
pub fn denegacion(motivo: &str) -> String {
    escribir(&objeto([(
        "hookSpecificOutput",
        objeto([
            ("hookEventName", Valor::Texto("PreToolUse".to_string())),
            ("permissionDecision", Valor::Texto("deny".to_string())),
            ("permissionDecisionReason", Valor::Texto(motivo.to_string())),
        ]),
    )]))
    // Imposible con estas formas (texto y objetos de dos niveles); vacío = «no denegar»: el lado
    // seguro cuando se trata de no bloquear al usuario.
    .unwrap_or_default()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn capa(n: &str) -> NombreDeCapa {
        NombreDeCapa::nuevo(n).unwrap()
    }

    #[test]
    fn el_frenazo_nombra_fichero_capa_y_orden() {
        let t = frenazo("C:\\x\\a.rs", &[capa("rust")]);
        assert!(t.contains("«C:\\x\\a.rs»"), "{t}");
        assert!(t.contains("«rust»"), "{t}");
        assert!(t.contains("get_preferences(capa: \"rust\")"), "{t}");
        assert!(t.contains("Cárgala una sola vez con"), "{t}");
        assert!(t.contains("repite solo las escrituras denegadas"), "{t}");
    }

    #[test]
    fn con_varias_capas_las_nombra_todas() {
        let t = frenazo("a.rs", &[capa("rust"), capa("php-js")]);
        assert!(t.contains("«rust», «php-js»"), "{t}");
        assert!(t.contains("get_preferences(capa: \"rust\") y get_preferences(capa: \"php-js\")"));
        assert!(t.contains("Cárgalas"), "{t}");
    }

    #[test]
    fn la_ruta_citada_va_acotada() {
        let t = frenazo(&"a".repeat(10_000), &[capa("rust")]);
        assert!(t.chars().count() < 600, "{}", t.chars().count());
        assert!(t.contains('…'));
    }

    #[test]
    fn la_denegacion_tiene_la_forma_del_contrato() {
        assert_eq!(
            denegacion("no"),
            r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"no"}}"#
        );
    }
}
