//! `engram importar`: importa memorias desde el `~/.claude`, un `.md`/carpeta o un JSON.
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::consola::importar`. Porte de
//! `bin/import.js`. Código de salida: 0 hecho o nada que importar, 1 simulación con nuevas,
//! 2 error de uso, 3 la base no existe.

use engram_motor::consola::importar;

/// Ejecuta la orden con `args` (lo que sigue a `importar`).
pub fn ejecutar(args: &[String]) -> i32 {
    importar::ejecutar_proceso(args)
}
