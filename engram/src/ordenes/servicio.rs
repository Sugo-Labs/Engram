//! `engram servicio <orden>`: arranca, para, reinicia o consulta el demonio (`start`, `stop`,
//! `restart`, `status [--json]`).
//!
//! Toda la lógica vive en `engram_motor::servicio`; aquí solo se entrega la línea de órdenes.
//! Código de salida: 0 hecho, 1 falló la operación, 2 error de uso.

use engram_motor::servicio;

/// Ejecuta la orden de servicio indicada en `args` (lo que sigue a `servicio`).
pub fn ejecutar(args: &[String]) -> i32 {
    servicio::ejecutar_proceso(args)
}
