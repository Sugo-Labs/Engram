//! Diferencial de las herramientas de la AGENDA (P6: `pending` y `handoff`) contra
//! `tests/datos/gen_herramientas_agenda.mjs`.
//!
//! Oráculo CONGELADO: `tests/datos/herramientas_agenda_node.json`, grabado el 2026-12-10 con
//! `congelar_oraculo.mjs` a partir de `gen_herramientas_agenda.mjs` y ya sin Node en la prueba. Tras borrar Node se
//! mantiene como los vectores del instalador (D-369): se edita a propósito revisando el diff.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.1.0 (spec de las capas, apartados 2 y 7): las
//! herramientas de preferencias dejaron de tener gemelo en Node. `edit_preference` y
//! `delete_preference` se retiraron (retocar y retirar son operaciones del plan), `set_preference`
//! ya no guarda una preferencia suelta sino que propone y confirma un plan, y `get_preferences`
//! lee por capas. Por eso los cuatro casos del oráculo que ejercen esas herramientas
//! ([`SIN_GEMELO_EN_NODE`]) NO se repiten aquí: se quedan en el JSON como acta de lo que hacía
//! Node. Su comportamiento nuevo lo prueban `almacen::preferencias` (plan, propuesta, repaso),
//! `herramientas::agenda::pruebas` (las herramientas) y `tests/demonio_agenda.rs` (por el demonio,
//! con el espejo). Los casos de `pending` y `handoff` siguen comparándose entero.

use super::{correr_sin_los_casos, Herramienta};

/// Casos del oráculo que usan herramientas de preferencias (ver la cabecera). Ninguno ejercita
/// `pending` ni `handoff`.
const SIN_GEMELO_EN_NODE: [&str; 4] = [
    "preferencias",
    "espejo-ajeno",
    "espejo-heredado",
    "espejo-sin-claude",
];

/// Las herramientas que cubre este oráculo (las de escritura tienen el suyo).
const CUBIERTAS: [Herramienta; 2] = [Herramienta::Pending, Herramienta::Handoff];

#[test]
fn herramientas_de_agenda_como_las_de_node() {
    let cob = correr_sin_los_casos("herramientas_agenda_node.json", &SIN_GEMELO_EN_NODE);
    // Cobertura mínima: si el guion se queda corto en silencio, la prueba lo dice.
    for h in CUBIERTAS {
        assert!(
            cob.por_herramienta.get(h.nombre()).copied().unwrap_or(0) >= 3,
            "{cob:?}"
        );
    }
    assert!(cob.pasos >= 60, "{cob:?}");
    eprintln!("diferencial de herramientas de la agenda: {cob:?}");
}
