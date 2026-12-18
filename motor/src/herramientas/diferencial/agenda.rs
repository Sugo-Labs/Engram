//! Diferencial de las herramientas de la AGENDA (P6: `pending`, `handoff` y las cuatro de
//! preferencias, con el espejo de preferencias escrito en un hogar temporal en los dos lados)
//! contra `tests/datos/gen_herramientas_agenda.mjs`.
//!
//! Oráculo CONGELADO: `tests/datos/herramientas_agenda_node.json`, grabado el 2026-12-10 con
//! `congelar_oraculo.mjs` a partir de `gen_herramientas_agenda.mjs` y ya sin Node en la prueba. Tras borrar Node se
//! mantiene como los vectores del instalador (D-369): se edita a propósito revisando el diff.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.1.0 (spec de las capas, apartado 2): las preferencias salen en orden estable (por «orden» y, a igualdad, por id ascendente), no con la última tocada primero como en Node. El oráculo se
//! editó a propósito en el commit de la fase 4; regenerarlo desde Node perdería ese cambio, así que
//! NO se regenera: si hay que tocarlo, se edita a mano revisando el diff.

use super::{correr, Herramienta};

/// Las herramientas que cubre este oráculo (las de escritura tienen el suyo).
const CUBIERTAS: [Herramienta; 6] = [
    Herramienta::Pending,
    Herramienta::Handoff,
    Herramienta::GetPreferences,
    Herramienta::SetPreference,
    Herramienta::EditPreference,
    Herramienta::DeletePreference,
];

#[test]
fn herramientas_de_agenda_como_las_de_node() {
    let cob = correr("herramientas_agenda_node.json");
    // Cobertura mínima: si el guion se queda corto en silencio, la prueba lo dice.
    for h in CUBIERTAS {
        assert!(
            cob.por_herramienta.get(h.nombre()).copied().unwrap_or(0) >= 3,
            "{cob:?}"
        );
    }
    assert!(
        cob.pasos >= 100 && cob.errores >= 30 && cob.dh >= 6,
        "{cob:?}"
    );
    // El espejo comparado byte a byte en varios pasos y sus mensajes por el registro.
    assert!(cob.espejo >= 10 && cob.registro >= 2, "{cob:?}");
    eprintln!("diferencial de herramientas de la agenda: {cob:?}");
}
