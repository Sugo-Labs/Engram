//! Generador de `src/embeddings/unicode_tablas.rs` (se ejecuta a mano, NO en la
//! compilación: así el motor no depende de ninguna herramienta externa para construirse).
//!
//! Uso:
//! `cargo run --example gen_unicode -- <unicode-data.cpp de llama.cpp> > motor/src/embeddings/unicode_tablas.rs`
//!
//! Lee la tabla del propio llama.cpp (la misma que usa `node-llama-cpp`) y escribe los
//! rangos de `\p{L}` y `\p{N}`. La prueba `tests/unicode_fuente.rs` vuelve a leer ese
//! fichero y comprueba punto de código a punto de código que las tablas versionadas
//! coinciden: si alguien actualiza llama.cpp, la prueba avisa y se regenera con este
//! comando.

#[path = "../tests/unicode_llama/mod.rs"]
mod unicode_llama;

use unicode_llama::{leer, LETRA, NUMERO};

fn escribir(nombre: &str, doc: &str, rangos: &[(u32, u32)]) {
    println!("/// {} rangos de {doc}.", rangos.len());
    println!("#[rustfmt::skip]");
    println!("pub const {nombre}: &[(u32, u32)] = &[");
    for fila in rangos.chunks(6) {
        let trozos: Vec<String> = fila
            .iter()
            .map(|(a, b)| format!("(0x{a:X}, 0x{b:X})"))
            .collect();
        println!("    {},", trozos.join(", "));
    }
    println!("];");
}

fn main() -> Result<(), String> {
    let ruta = std::env::args()
        .nth(1)
        .ok_or("uso: gen_unicode <unicode-data.cpp de llama.cpp>")?;
    let tabla = leer(&ruta)?;
    println!("//! GENERADO por `cargo run --example gen_unicode` desde `src/unicode-data.cpp` de");
    println!(
        "//! llama.cpp (idéntico en el de `node-llama-cpp` 3.21.1 y en `llama-cpp-sys-2` 0.1.161)."
    );
    println!(
        "//! No editar a mano: la prueba `tests/unicode_fuente.rs` lo contrasta con esa fuente."
    );
    println!("//! Rangos cerrados `[ini, fin]`, ordenados y disjuntos.");
    println!();
    escribir("LETRAS", "`\\p{L}`", &tabla.rangos_con(LETRA));
    println!();
    escribir("NUMEROS", "`\\p{N}`", &tabla.rangos_con(NUMERO));
    Ok(())
}
