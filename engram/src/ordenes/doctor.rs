//! `engram doctor`: diagnóstico del entorno de ejecución.
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::consola::doctor`. Porte de `bin/doctor.js`.
//! Código de salida: 0 hecho, 2 error de uso, 3 una `--db` que no existe.

use engram_motor::consola::doctor;

/// Ejecuta la orden con `args` (lo que sigue a `doctor`).
pub fn ejecutar(args: &[String]) -> i32 {
    doctor::ejecutar_proceso(args)
}
