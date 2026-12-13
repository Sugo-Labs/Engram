//! `engram almacen <suborden>`: mantenimiento del almacén de memorias (`estado`, `verificar`,
//! `copia`, `migrar`, `reparar`, `grafo`, `topics`, `estadisticas`, `reflexionar`, `cosecha` y
//! `reindexar`).
//!
//! Toda la lógica vive en `engram_motor::almacen::consola`; aquí solo se entrega la línea de
//! órdenes. Código de salida: 0 hecho, 1 falló la operación, 2 error de uso.

use engram_motor::almacen::consola;

/// Ejecuta la suborden indicada en `args` (lo que sigue a `almacen`).
pub fn ejecutar(args: &[String]) -> i32 {
    consola::ejecutar_proceso(args)
}
