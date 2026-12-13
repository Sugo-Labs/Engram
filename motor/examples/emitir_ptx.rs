//! Regenera las copias del PTX de `tests/datos/ptx/` (se ejecuta a mano, NO en la compilación).
//!
//! Uso: `cargo run --example emitir_ptx`
//!
//! Por qué hay copias: el PTX se genera en ejecución (decisión G-3), de modo que no hay paso de
//! construcción que lo produzca. Las copias hacen visible en git cada cambio del texto, y la
//! prueba `tests/ptx_emisor.rs` exige que el emisor produzca exactamente esos bytes: si un cambio
//! del emisor es INTENCIONADO, se regenera con este comando y el diff de git lo enseña. Escribe
//! los ficheros directamente, sin redirección de consola, para que el fin de línea y la
//! codificación sean exactamente los del texto emitido en cualquier sistema.

use engram_motor::inferencia::dispositivo::Variante;
use engram_motor::inferencia::gpu::ptx;
use std::path::PathBuf;

/// Las dos variantes del módulo: una copia por cada una.
const VARIANTES: [Variante; 2] = [Variante::Tensores, Variante::Dp4a];

fn main() -> Result<(), String> {
    let carpeta = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/datos/ptx");
    std::fs::create_dir_all(&carpeta).map_err(|e| e.to_string())?;
    for v in VARIANTES {
        let texto = ptx::modulo(v).map_err(|e| e.to_string())?.texto;
        let ruta = carpeta.join(format!("{}.ptx", v.nombre()));
        std::fs::write(&ruta, texto).map_err(|e| format!("{}: {e}", ruta.display()))?;
        println!("escrito {}", ruta.display());
    }
    Ok(())
}
