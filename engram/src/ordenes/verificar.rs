//! `engram verificar`: autodiagnóstico de coherencia de la instalación.
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::consola::verificar`. Porte de
//! `bin/verify.js`. Código de salida: 0 verde o avisos, 1 fallo duro, 2 error de uso, 3 la base no
//! existe.

use engram_motor::consola::verificar;

/// Ejecuta la orden con `args` (lo que sigue a `verificar`).
pub fn ejecutar(args: &[String]) -> i32 {
    verificar::ejecutar_proceso(args)
}
