//! Pruebas sin modelos del dueño de la carga: lo que se lee de la configuración.

use super::*;
use std::path::PathBuf;

fn config(pares: &[(&str, &str)]) -> Config {
    Config::desde_pares(pares.iter().copied())
}

#[test]
fn contexto_del_embebedor_del_catalogo_o_4096() {
    let ctx = |v: &str| contexto_embebedor(&config(&[("ENGRAM_QWEN_CTX", v)]));
    assert_eq!(contexto_embebedor(&config(&[])), 4096);
    assert_eq!(ctx("2048"), 2048);
    assert_eq!(ctx("512"), 512);
    // Fuera del tipo o del rango del catálogo (512 a 32768): 4096 (D-731). Antes un cero o un
    // negativo llegaban a la carga, que los rechazaba.
    for malo in ["1024tokens", "x", "", "0", "-5", "511", "32769"] {
        assert_eq!(ctx(malo), 4096, "{malo:?}");
    }
}

#[test]
fn presupuesto_del_reranker_sale_de_la_configuracion() {
    let p = |pares: &[(&str, &str)]| {
        Proveedores::desde_config(&config(pares), Path::new("."), None).presupuesto
    };
    assert_eq!(
        p(&[("ENGRAM_RERANK_CPU_MS", "0")]),
        PresupuestoProcesador::Ms(0)
    );
}

#[test]
fn rutas_por_defecto_y_por_variable_del_dueno_de_rutas() {
    let raiz = PathBuf::from("raiz-de-prueba");
    let p = Proveedores::desde_config(&config(&[]), &raiz, None);
    let modelos = raiz.join("data").join("models");
    assert_eq!(
        p.embebedor.ruta(),
        modelos.join("Qwen3-Embedding-0.6B-Q8_0.gguf")
    );
    assert_eq!(
        p.reranker.ruta(),
        modelos.join("bge-reranker-v2-m3-Q8_0.gguf")
    );
    let p = Proveedores::desde_config(
        &config(&[
            ("ENGRAM_QWEN_GGUF", "otro/q.gguf"),
            ("ENGRAM_RERANKER_GGUF", ""),
        ]),
        &raiz,
        None,
    );
    assert_eq!(p.embebedor.ruta(), Path::new("otro/q.gguf"));
    // Vacía cuenta como ausente (el `||` de Node).
    assert_eq!(
        p.reranker.ruta(),
        modelos.join("bge-reranker-v2-m3-Q8_0.gguf")
    );
}
