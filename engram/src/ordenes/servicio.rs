//! `engram servicio <orden>`: registra el arranque automático del demonio por usuario y lo
//! arranca, para, reinicia o consulta (`install`, `uninstall`, `start`, `stop`, `restart`,
//! `status [--json]`). Equivale a `node bin/service.js`.
//!
//! Toda la lógica vive en `engram_motor::servicio`; aquí solo se entrega la línea de órdenes.
//! Código de salida: 0 hecho, 1 falló la operación, 2 error de uso.

use engram_motor::servicio;

/// Ejecuta la orden de servicio indicada en `args` (lo que sigue a `servicio`).
pub fn ejecutar(args: &[String]) -> i32 {
    servicio::ejecutar_proceso(args)
}
