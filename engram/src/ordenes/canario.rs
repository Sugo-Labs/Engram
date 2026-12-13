//! `engram canario`: mide el crowding y la salud del recall sobre el registro real del hook (porte de `bin/analyze-hook-log.js`).
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::canario::orden_canario`. Código de salida: ver
//! la documentación de esa orden.

use engram_motor::canario::{ejecutar_proceso, orden_canario};

/// Ejecuta la orden con `args` (lo que sigue a `canario`).
pub fn ejecutar(args: &[String]) -> i32 {
    ejecutar_proceso(orden_canario::ejecutar, args)
}
