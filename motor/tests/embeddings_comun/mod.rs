#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
//! Andamiaje común de las pruebas del embebedor (y de su banco de medida): lectura de las
//! referencias, estadísticos y localización del modelo.
//!
//! Variables de entorno de pruebas (si falta alguna, las pruebas FALLAN diciendo qué falta
//! y dónde se espera; saltarse en silencio dejaría la paridad sin verificar). Las máquinas que
//! no pueden tener estos ficheros (la integración continua) renuncian a propósito con
//! `ENGRAM_PRUEBAS_SIN_MODELOS=1`: entonces cada prueba sin su fichero se omite con un aviso por
//! la salida de error (regla y texto del aviso: `tests/comun/sin_modelos.rs`):
//! - `ENGRAM_PRUEBAS_GGUF`: ruta de `Qwen3-Embedding-0.6B-Q8_0.gguf`.
//! - `ENGRAM_PRUEBAS_REF_VECTORES`: `referencia.json` (300 textos reales del corpus del
//!   dueño con su vector guardado). Datos PERSONALES: no se versionan ni se copian.
//! - `ENGRAM_PRUEBAS_REF_LLAMA`: `referencia-llama.json` (ids de token y vector de
//!   llama.cpp de esos mismos textos, más los casos de esquina del tokenizador).
//! - La referencia de textos largos es sintética y SÍ va versionada:
//!   `tests/datos/embeddings_largos.json` (la generó `tests/datos/gen_embeddings_largos.mjs`, retirado con Node, D-724,
//!   con el código real de Node).
#![expect(
    clippy::expect_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
// `allow` y no `expect`: este módulo lo incluyen varios binarios de pruebas y cada uno usa solo parte
// de sus ayudantes; una expectativa fallaría en los que lo usan todo (dueño único del andamiaje).
#![allow(
    dead_code,
    reason = "andamiaje de pruebas: cada binario usa solo parte de sus ayudantes"
)]

use engram_motor::json::{leer, Valor};
use std::path::PathBuf;

// Dueño de la renuncia explícita; se reexporta para que las suites que ya incluyen este módulo
// (y `reranker_comun`) le pidan la decisión sin montarlo cada una por su cuenta.
#[path = "../comun/sin_modelos.rs"]
pub mod sin_modelos;

/// Variable con la ruta del GGUF del embebedor.
pub const GGUF: &str = "ENGRAM_PRUEBAS_GGUF";
/// Variable con la ruta de `referencia.json` (textos reales y su vector guardado).
pub const REF_VECTORES: &str = "ENGRAM_PRUEBAS_REF_VECTORES";
/// Variable con la ruta de `referencia-llama.json` (oráculo de llama.cpp).
pub const REF_LLAMA: &str = "ENGRAM_PRUEBAS_REF_LLAMA";

/// Valor de una variable de entorno de pruebas o fallo con instrucciones.
pub fn variable(nombre: &str, que_es: &str) -> String {
    std::env::var(nombre).unwrap_or_else(|_| {
        panic!("falta la variable de entorno {nombre}: debe apuntar a {que_es}")
    })
}

/// Ruta del GGUF de pruebas.
pub fn ruta_gguf() -> PathBuf {
    let ruta = PathBuf::from(variable(
        GGUF,
        "Qwen3-Embedding-0.6B-Q8_0.gguf (p. ej. data/models/ del repo)",
    ));
    assert!(
        ruta.is_file(),
        "no existe el GGUF de pruebas {}",
        ruta.display()
    );
    ruta
}

/// Lee un JSON con `motor::json`.
pub fn leer_json(ruta: &std::path::Path) -> Valor {
    let texto = std::fs::read_to_string(ruta)
        .unwrap_or_else(|e| panic!("no se pudo leer {}: {e}", ruta.display()));
    leer(&texto).unwrap_or_else(|e| panic!("{} no es JSON válido: {e}", ruta.display()))
}

/// Lista de reales de un valor JSON.
pub fn vec_f32(v: &Valor) -> Vec<f32> {
    v.como_lista()
        .expect("se esperaba una lista de reales")
        .iter()
        .map(|x| x.como_numero().expect("se esperaba un real") as f32)
        .collect()
}

/// Lista de enteros de un valor JSON.
pub fn vec_u32(v: &Valor) -> Vec<u32> {
    v.como_lista()
        .expect("se esperaba una lista de enteros")
        .iter()
        .map(|x| x.como_numero().expect("se esperaba un entero") as u32)
        .collect()
}

/// Coseno de dos vectores (no asume que estén normalizados).
pub fn coseno(a: &[f32], b: &[f32]) -> f64 {
    let (mut ab, mut aa, mut bb) = (0f64, 0f64, 0f64);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (*x as f64, *y as f64);
        ab += x * y;
        aa += x * x;
        bb += y * y;
    }
    ab / (aa.sqrt() * bb.sqrt()).max(1e-30)
}

/// FNV-1a de 64 bits sobre los bits de los reales: cualquier diferencia de un solo bit cambia
/// la huella. La comparten el banco de la inferencia (`examples/banco_inferencia.rs`) y la prueba
/// de huellas fijas (`tests/huellas_fijas.rs`): una sola definición, para que lo que imprime el
/// banco sea exactamente lo que fija la prueba.
pub fn huella(valores: &[f32]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for v in valores {
        for b in v.to_bits().to_le_bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

/// Media aritmética.
pub fn media(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len().max(1) as f64
}

/// Un texto real de la referencia con lo que se guardó y lo que dio llama.cpp.
pub struct CasoCorto {
    pub texto: String,
    pub guardado: Vec<f32>,
    pub tokens_llama: Vec<u32>,
    pub vector_llama: Vec<f32>,
}

/// Los 300 textos de la referencia personal cruzados con el oráculo de llama.cpp.
pub fn casos_cortos() -> Vec<CasoCorto> {
    let r = leer_json(&PathBuf::from(variable(
        REF_VECTORES,
        "referencia.json (300 textos con su vector guardado)",
    )));
    let l = leer_json(&PathBuf::from(variable(
        REF_LLAMA,
        "referencia-llama.json (ids de token y vectores de llama.cpp)",
    )));
    let muestra = r
        .campo("muestra")
        .and_then(Valor::como_lista)
        .expect("referencia sin 'muestra'");
    let items = l
        .campo("items")
        .and_then(Valor::como_lista)
        .expect("referencia sin 'items'");
    assert_eq!(
        muestra.len(),
        items.len(),
        "las referencias tienen distinto número de textos"
    );
    muestra
        .iter()
        .zip(items)
        .map(|(a, b)| {
            assert_eq!(
                a.campo("id"),
                b.campo("id"),
                "referencias desalineadas por id"
            );
            CasoCorto {
                texto: a
                    .campo("text")
                    .and_then(Valor::como_texto)
                    .expect("texto")
                    .to_string(),
                guardado: vec_f32(a.campo("vector").expect("vector guardado")),
                tokens_llama: vec_u32(b.campo("tokens").expect("tokens")),
                vector_llama: vec_f32(b.campo("vector").expect("vector llama")),
            }
        })
        .collect()
}

/// Casos de esquina del tokenizador: texto e ids que da llama.cpp.
pub fn esquinas() -> Vec<(String, Vec<u32>)> {
    let l = leer_json(&PathBuf::from(variable(
        REF_LLAMA,
        "referencia-llama.json (ids de token y vectores de llama.cpp)",
    )));
    l.campo("esquinas")
        .and_then(Valor::como_lista)
        .expect("referencia sin 'esquinas'")
        .iter()
        .map(|e| {
            (
                e.campo("text")
                    .and_then(Valor::como_texto)
                    .expect("texto")
                    .to_string(),
                vec_u32(e.campo("tokens").expect("tokens")),
            )
        })
        .collect()
}

/// Un texto largo sintético con lo que hizo Node con él.
pub struct CasoLargo {
    pub etiqueta: String,
    pub texto: String,
    /// Ids de token según Node (marca de fin incluida).
    pub ids: Vec<u32>,
    /// Vector de Node; `None` si Node lo rechazó por no caber en el contexto.
    pub vector: Option<Vec<f32>>,
    pub error: Option<String>,
    pub ms_node: f64,
}

/// La referencia de textos largos generada con el código real de Node.
pub fn casos_largos() -> Vec<CasoLargo> {
    let ruta = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/datos/embeddings_largos.json");
    let r = leer_json(&ruta);
    r.campo("items")
        .and_then(Valor::como_lista)
        .expect("referencia de largos sin 'items'")
        .iter()
        .map(|i| CasoLargo {
            etiqueta: i
                .campo("etiqueta")
                .and_then(Valor::como_texto)
                .expect("etiqueta")
                .to_string(),
            texto: i
                .campo("texto")
                .and_then(Valor::como_texto)
                .expect("texto")
                .to_string(),
            ids: vec_u32(i.campo("ids").expect("ids")),
            vector: i.campo("vector").map(vec_f32),
            error: i
                .campo("error")
                .and_then(Valor::como_texto)
                .map(str::to_string),
            ms_node: i
                .campo("ms")
                .and_then(Valor::como_numero)
                .unwrap_or(f64::NAN),
        })
        .collect()
}
