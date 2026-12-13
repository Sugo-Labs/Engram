//! `engram cambiar-embebedor`: asegura el embebedor de producción y reindexa el corpus.
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::consola::cambiar_embebedor`. Porte de
//! `bin/use-embedder.js`. Código de salida: 0 hecho, 1 backend no soportado o falló un paso, 2
//! error de uso, 3 la base no existe.

use engram_motor::consola::cambiar_embebedor;

/// Ejecuta la orden con `args` (lo que sigue a `cambiar-embebedor`).
pub fn ejecutar(args: &[String]) -> i32 {
    cambiar_embebedor::ejecutar_proceso(args)
}
