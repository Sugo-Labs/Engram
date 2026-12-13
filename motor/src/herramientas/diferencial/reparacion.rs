//! Diferencial de `repair` (P7: vectores ausentes, `content_hash` legacy, sesiones mal
//! etiquetadas, grafo y corpus vacío, con y sin `dry_run`) contra
//! `tests/datos/gen_herramientas_reparacion.mjs`.
//!
//! Oráculo CONGELADO: `tests/datos/herramientas_reparacion_node.json`, grabado el 2026-12-10 con
//! `congelar_oraculo.mjs` a partir de ese generador y ya sin Node en la prueba. Tras borrar Node se
//! mantiene como los vectores del instalador (D-369): se edita a propósito revisando el diff.

use super::{correr, Herramienta};

#[test]
fn repair_como_el_de_node() {
    let cob = correr("herramientas_reparacion_node.json");
    // Cobertura mínima: si el guion se queda corto en silencio, la prueba lo dice.
    assert!(
        cob.por_herramienta
            .get(Herramienta::Repair.nombre())
            .copied()
            .unwrap_or(0)
            >= 12,
        "{cob:?}"
    );
    // El fallo del embebedor a mitad (con el vector anterior ya guardado) y su repetición.
    assert!(cob.errores >= 2, "{cob:?}");
    eprintln!("diferencial de repair: {cob:?}");
}
