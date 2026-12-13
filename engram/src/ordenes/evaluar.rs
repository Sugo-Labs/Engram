//! `engram evaluar`: banco de calidad del recall.
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::consola::evaluar`. Porte de `bin/eval.js`.
//! Código de salida: 0 hecho o sin regresiones, 1 regresión o fallo, 2 error de uso o conjunto
//! golden ausente, 3 la base no existe.

use engram_motor::consola::evaluar;

/// Ejecuta la orden con `args` (lo que sigue a `evaluar`).
pub fn ejecutar(args: &[String]) -> i32 {
    evaluar::ejecutar_proceso(args)
}
