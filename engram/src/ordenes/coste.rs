//! `engram coste`: coste de contexto de Engram (transcripts o, con `--arranque`, el del arranque).
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::hooks::coste_consola`. Funde
//! `bin/context-cost.js` y `bin/boot-cost.js`. Código de salida: 0 hecho, 1 falló, 2 error de uso.

use engram_motor::hooks::coste_consola;

/// Ejecuta la orden con `args` (lo que sigue a `coste`).
pub fn ejecutar(args: &[String]) -> i32 {
    coste_consola::ejecutar_proceso(args)
}
