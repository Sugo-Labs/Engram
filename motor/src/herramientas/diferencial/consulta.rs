//! Diferencial de las herramientas de INSPECCIÓN (P7: `list_memories` y `stats`, sobre un corpus
//! sembrado con las propias herramientas de escritura) contra
//! `tests/datos/gen_herramientas_consulta.mjs`.
//!
//! Oráculo CONGELADO: `tests/datos/herramientas_consulta_node.json`, grabado el 2026-12-10 con
//! `congelar_oraculo.mjs` a partir de `gen_herramientas_consulta.mjs` y ya sin Node en la prueba. Tras borrar Node se
//! mantiene como los vectores del instalador (D-369): se edita a propósito revisando el diff.

use super::{correr, Herramienta};

#[test]
fn herramientas_de_consulta_como_las_de_node() {
    let cob = correr("herramientas_consulta_node.json");
    // Cobertura mínima: si el guion se queda corto en silencio, la prueba lo dice.
    for (h, minimo) in [(Herramienta::ListMemories, 40), (Herramienta::Stats, 6)] {
        assert!(
            cob.por_herramienta.get(h.nombre()).copied().unwrap_or(0) >= minimo,
            "{cob:?}"
        );
    }
    assert!(
        cob.errores >= 6 && cob.dh >= 7 && cob.tipo_del_alta >= 1,
        "{cob:?}"
    );
    eprintln!("diferencial de herramientas de consulta: {cob:?}");
}
