#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Valida las tablas Unicode versionadas (`\p{L}`, `\p{N}`) y los blancos contra la
//! fuente verificable: `unicode-data.cpp` de llama.cpp, codepoint a codepoint.
//!
//! Variable de entorno de pruebas: `ENGRAM_PRUEBAS_UNICODE_DATA` = ruta de ese fichero
//! (por ejemplo `src/unicode-data.cpp` dentro de la fuente de llama.cpp o de
//! `llama-cpp-sys-2`). Si falta, la prueba FALLA con un mensaje claro: saltarse en
//! silencio dejaría la paridad del pre-tokenizador sin verificar. Las máquinas que no pueden tener el
//! fichero (la integración continua) renuncian a propósito con `ENGRAM_PRUEBAS_SIN_MODELOS=1`: cada
//! prueba se omite entonces con un aviso `OMITIDA` por la salida de error (regla:
//! `tests/comun/sin_modelos.rs`).

#[path = "comun/sin_modelos.rs"]
mod sin_modelos;
mod unicode_llama;

use engram_motor::embeddings::unicode::{es_blanco, es_letra, es_numero};
use unicode_llama::{leer, LETRA, NUMERO};

const VARIABLE: &str = "ENGRAM_PRUEBAS_UNICODE_DATA";

fn tabla() -> unicode_llama::TablaLlama {
    let ruta = std::env::var(VARIABLE).unwrap_or_else(|_| {
        panic!(
            "falta la variable de entorno {VARIABLE}: debe apuntar a `src/unicode-data.cpp` \
             de llama.cpp (p. ej. la del crate llama-cpp-sys-2 o la de node-llama-cpp)"
        )
    });
    leer(&ruta).unwrap()
}

#[test]
fn letras_y_numeros_coinciden_con_llama_cpp() {
    if sin_modelos::omitir_si_falta("letras_y_numeros_coinciden_con_llama_cpp", &[VARIABLE]) {
        return;
    }
    let t = tabla();
    let (mut mal_letra, mut mal_numero) = (Vec::new(), Vec::new());
    for cp in 0..0x110000u32 {
        let Some(c) = char::from_u32(cp) else {
            continue;
        };
        let b = t.banderas(cp);
        if es_letra(c) != (b & LETRA != 0) {
            mal_letra.push(cp);
        }
        if es_numero(c) != (b & NUMERO != 0) {
            mal_numero.push(cp);
        }
    }
    assert!(
        mal_letra.is_empty() && mal_numero.is_empty(),
        "difieren de llama.cpp: {} letras (p. ej. {:X?}) y {} números (p. ej. {:X?}); \
         regenerar con `cargo run --example gen_unicode`",
        mal_letra.len(),
        &mal_letra[..mal_letra.len().min(8)],
        mal_numero.len(),
        &mal_numero[..mal_numero.len().min(8)]
    );
}

#[test]
fn blancos_de_std_coinciden_con_llama_cpp() {
    if sin_modelos::omitir_si_falta("blancos_de_std_coinciden_con_llama_cpp", &[VARIABLE]) {
        return;
    }
    let t = tabla();
    for cp in 0..0x110000u32 {
        let Some(c) = char::from_u32(cp) else {
            continue;
        };
        assert_eq!(es_blanco(c), t.blancos.contains(&cp), "U+{cp:04X}");
    }
}
