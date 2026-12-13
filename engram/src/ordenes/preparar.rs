//! `engram preparar`: orquestador del corpus de una instalación nueva (base, modelo, relleno,
//! bloques de configuración y validación). Equivale a `node bin/setup.js`.
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::preparacion`. Código de salida: 0 hecho,
//! 1 si falla un paso que aborta (base, modelo).

use engram_motor::preparacion::ejecutar_proceso;

/// Ejecuta la orden con `args` (lo que sigue a `preparar`).
pub fn ejecutar(args: &[String]) -> i32 {
    ejecutar_proceso(args)
}
