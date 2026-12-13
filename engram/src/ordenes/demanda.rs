//! `engram demanda`: sonda de demanda de captura sobre los transcripts (porte de `bin/demand-probe.js`).
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::canario::orden_demanda`. Código de salida: ver
//! la documentación de esa orden.

use engram_motor::canario::{ejecutar_proceso, orden_demanda};

/// Ejecuta la orden con `args` (lo que sigue a `demanda`).
pub fn ejecutar(args: &[String]) -> i32 {
    ejecutar_proceso(orden_demanda::ejecutar, args)
}
