//! `engram colmena <orden>`: las órdenes de la Colmena (`unir`, `salir`, `quien`, `preguntar`,
//! `compartir`, `ocultar`).
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::consola::colmena`. Sustituye a
//! `bin/hive.js`, pero NO abre un nodo propio: pregunta y avala por el enlace del demonio. Código
//! de salida: 0 hecho, 1 fallo, 2 error de uso.

use engram_motor::consola::colmena;

/// Ejecuta la orden con `args` (lo que sigue a `colmena`).
pub fn ejecutar(args: &[String]) -> i32 {
    colmena::ejecutar_proceso(args)
}
