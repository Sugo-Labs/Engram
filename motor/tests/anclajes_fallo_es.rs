//! Un fallo de E/S al leer los anclajes no se memoriza como «sin anclajes» y se cuenta.
//!
//! Vive en `tests/` (proceso propio) porque el contador es global del proceso y `health` lo enseña:
//! en la suite de la librería contaminaría las pruebas que comparan el informe de `health`.

use engram_motor::recall::anclajes::{lecturas_fallidas, umbrales_del_backend};

const COMPLETO: &str = r#"{"A1_ruido":{"mean":0.3,"p10":0.1,"p50":0.3,"p90":0.5,"p95":0.55,"p99":0.6},
    "A2_relevante":{"mean":0.6,"p10":0.4,"p50":0.6,"p90":0.7,"p95":0.75,"p99":0.8}}"#;

/// Un directorio donde debería haber un fichero da un error de lectura que NO es `NotFound`: el
/// recall cae a la reserva ahora, pero en cuanto el fichero es legible se usa (no queda
/// memorizada la ausencia para toda la vida del proceso).
#[test]
fn un_fallo_de_es_se_cuenta_y_no_se_memoriza() {
    let d = std::env::temp_dir().join(format!("engram-anclajes-fallo-es-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("anchors-e.json")).unwrap();
    let antes = lecturas_fallidas();
    assert_eq!(umbrales_del_backend("e", &d), None);
    assert!(lecturas_fallidas() > antes);
    std::fs::remove_dir(d.join("anchors-e.json")).unwrap();
    std::fs::write(d.join("anchors-e.json"), COMPLETO).unwrap();
    assert_eq!(umbrales_del_backend("e", &d).map(|t| t.base), Some(0.55));
    let _ = std::fs::remove_dir_all(&d);
}
