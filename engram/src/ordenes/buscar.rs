//! `engram buscar`: recall desde la terminal, con el embebedor cargado en el propio proceso.
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::consola::buscar`. Porte de
//! `bin/search.js`. Código de salida: 0 hecho, 1 falló, 2 error de uso, 3 la base no existe.

use engram_motor::consola::buscar;

/// Ejecuta la orden con `args` (lo que sigue a `buscar`).
pub fn ejecutar(args: &[String]) -> i32 {
    buscar::ejecutar_proceso(args)
}
