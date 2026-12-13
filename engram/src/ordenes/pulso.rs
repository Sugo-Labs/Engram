//! `engram pulso`: pulso diario del bucle autoevaluable (porte de `bin/pulse.js`).
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::canario::orden_pulso`. Código de salida: ver
//! la documentación de esa orden.

use engram_motor::canario::{ejecutar_proceso, orden_pulso};

/// Ejecuta la orden con `args` (lo que sigue a `pulso`).
pub fn ejecutar(args: &[String]) -> i32 {
    ejecutar_proceso(orden_pulso::ejecutar, args)
}
