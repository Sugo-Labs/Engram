//! `engram metamorficas`: propiedades metamórficas del recall (evaluación sin oráculo).
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::consola::metamorficas`. Porte de
//! `bin/test-metamorphic.js`. Código de salida: 0 hecho, 1 falló, 3 la base no existe.

use engram_motor::consola::metamorficas;

/// Ejecuta la orden con `args` (lo que sigue a `metamorficas`).
pub fn ejecutar(args: &[String]) -> i32 {
    metamorficas::ejecutar_proceso(args)
}
