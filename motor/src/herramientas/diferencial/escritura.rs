//! Diferencial de las herramientas de ESCRITURA (P5: `remember`, `correct`, `forget`,
//! `supersede`, `unsupersede`, `mark_useful`, `propose_reflection`) contra
//! `tests/datos/gen_herramientas_escritura.mjs`.
//!
//! Oráculo CONGELADO: `tests/datos/herramientas_escritura_node.json`, grabado el 2026-12-10 con
//! `congelar_oraculo.mjs` a partir de `gen_herramientas_escritura.mjs` y ya sin Node en la prueba. Tras borrar Node se
//! mantiene como los vectores del instalador (D-369): se edita a propósito revisando el diff.

use super::{correr, Herramienta};

/// Las herramientas que cubre este oráculo (las de la agenda tienen el suyo).
const CUBIERTAS: [Herramienta; 7] = [
    Herramienta::Remember,
    Herramienta::Correct,
    Herramienta::Forget,
    Herramienta::Supersede,
    Herramienta::Unsupersede,
    Herramienta::MarkUseful,
    Herramienta::ProposeReflection,
];

#[test]
fn herramientas_de_escritura_como_las_de_node() {
    let cob = correr("herramientas_escritura_node.json");
    // Cobertura mínima: si el guion se queda corto en silencio, la prueba lo dice.
    for h in CUBIERTAS {
        assert!(
            cob.por_herramienta.get(h.nombre()).copied().unwrap_or(0) >= 3,
            "{cob:?}"
        );
    }
    assert!(
        cob.pasos >= 150 && cob.errores >= 40 && cob.dh >= 10,
        "{cob:?}"
    );
    assert!(
        cob.registro >= 3
            && cob.canario >= 4
            && cob.da2 >= 1
            && cob.da3 >= 1
            && cob.tipo_del_alta >= 1,
        "{cob:?}"
    );
    eprintln!("diferencial de herramientas de escritura: {cob:?}");
}
