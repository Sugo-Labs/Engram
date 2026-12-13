//! `engram afinar`: lazo de autorregulación de la profundidad automática (porte de `bin/autodepth-tune.js`).
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::canario::orden_afinar`. Código de salida: ver
//! la documentación de esa orden.

use engram_motor::canario::{ejecutar_proceso, orden_afinar};

/// Ejecuta la orden con `args` (lo que sigue a `afinar`).
pub fn ejecutar(args: &[String]) -> i32 {
    ejecutar_proceso(orden_afinar::ejecutar, args)
}
