//! El cargador compartido ([`Proveedores`]) con los modelos REALES: carga el embebedor y el
//! reranker por la misma puerta que usan el demonio y la consola y comprueba que funcionan.
//! Solo con las variables de entorno de pruebas (`ENGRAM_PRUEBAS_GGUF` y
//! `ENGRAM_PRUEBAS_GGUF_RERANKER`); sin ellas la prueba está ignorada.

use engram_motor::config::Config;
use engram_motor::modelos::Proveedores;
use engram_motor::reranker::proveedor::Puntuador;
use std::path::Path;

#[test]
#[ignore = "modelos reales: ENGRAM_PRUEBAS_GGUF y ENGRAM_PRUEBAS_GGUF_RERANKER (cargo test --release --test modelos_cargador -- --ignored --nocapture)"]
fn los_proveedores_cargan_y_funcionan_con_los_modelos_reales() {
    let qwen = std::env::var("ENGRAM_PRUEBAS_GGUF").unwrap();
    let bge = std::env::var("ENGRAM_PRUEBAS_GGUF_RERANKER").unwrap();
    let config = Config::desde_pares([
        ("ENGRAM_QWEN_GGUF", qwen.as_str()),
        ("ENGRAM_RERANKER_GGUF", bge.as_str()),
    ]);
    let p = Proveedores::desde_config(&config, Path::new("raiz-que-no-se-usa"), None);
    assert!(!p.embebedor.esta_cargado() && !p.reranker.esta_cargado());
    let v = p.embebedor.embeber_documento("hola mundo").unwrap();
    assert_eq!(v.len(), engram_motor::embeddings::DIMENSION);
    assert!(p.embebedor.esta_cargado());
    let puntos = p
        .reranker
        .puntuar("gato", &["un gato duerme", "la bolsa sube"])
        .unwrap();
    assert!(puntos[0] > puntos[1]);
}
