//! Diferencial de la herramienta `recall` (P7) contra `tests/datos/gen_herramientas_recall.mjs`:
//! las tres ramas (simple, reranker, experimento), el render escalonado con la sesión, los
//! puentes, la tarjeta del MISS, el canario y la exposición que escribe el motor.
//!
//! Oráculo CONGELADO: `tests/datos/herramientas_recall_node.json`, grabado el 2026-12-10 con
//! `congelar_oraculo.mjs` a partir de `gen_herramientas_recall.mjs` y ya sin Node en la prueba. Tras borrar Node se
//! mantiene como los vectores del instalador (D-369): se edita a propósito revisando el diff.

use super::{correr, Herramienta};

#[test]
fn recall_como_el_de_node() {
    let cob = correr("herramientas_recall_node.json");
    // Cobertura mínima: si el guion se queda corto en silencio, la prueba lo dice.
    let n = cob
        .por_herramienta
        .get(Herramienta::Recall.nombre())
        .copied()
        .unwrap_or(0);
    assert!(n >= 90 && cob.errores >= 10 && cob.dh >= 5, "{cob:?}");
    assert!(cob.canario >= 70 && cob.registro >= 1, "{cob:?}");
    // D-730 ejercido: hay pasos (reranker, juez) donde Node contaba exposición de más.
    assert!(cob.exposicion_de_node >= 1, "{cob:?}");
    // D-731 ejercido: el paso sin equivalente se recorre (su estado se compara).
    assert!(cob.respuesta_sin_equivalente >= 1, "{cob:?}");
    eprintln!("diferencial de la herramienta recall: {cob:?}");
}
