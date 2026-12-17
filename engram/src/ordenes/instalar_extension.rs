//! `engram instalar-extension`: pone la extensión de VS Code de Engram en los editores en uso.
//!
//! Cáscara fina: la lógica vive en `engram_motor::instalador::orden_extension` y en su dueño,
//! `engram_motor::instalador::extension_editor`. Código de salida: 0 al día, 1 algún editor sin
//! ella, 2 uso erróneo.

use engram_motor::instalador::orden_extension::ejecutar_proceso;

/// Ejecuta la orden con `args` (los interpreta `ejecutar_proceso`, su dueño).
pub fn ejecutar(args: &[String]) -> i32 {
    ejecutar_proceso(args)
}
