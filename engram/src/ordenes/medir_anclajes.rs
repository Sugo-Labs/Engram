//! `engram medir-anclajes`: mide los anclajes de escala del coseno del embebedor activo.
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::consola::medir_anclajes`. Porte de
//! `bin/measure-anchors.js`. Código de salida: 0 hecho, 1 falló la medición, 2 error de uso, 3 la
//! base no existe.

use engram_motor::consola::medir_anclajes;

/// Ejecuta la orden con `args` (lo que sigue a `medir-anclajes`).
pub fn ejecutar(args: &[String]) -> i32 {
    medir_anclajes::ejecutar_proceso(args)
}
