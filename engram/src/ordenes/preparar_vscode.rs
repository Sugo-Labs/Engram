//! `engram preparar-vscode`: registra el servidor MCP en el `.vscode/settings.json` de la raíz de la
//! instalación. Equivale a `node bin/setup-vscode.js`.
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::instalador::vscode`. Sin opciones salvo
//! `--help`/`-h` (enseña el uso y no escribe); cualquier otra es un error de uso. Código de
//! salida: 0 hecho, 1 si los ajustes no se pueden leer o escribir, 2 opción desconocida.

use engram_motor::instalador::vscode::ejecutar_proceso;

/// Ejecuta la orden con `args` (los interpreta `ejecutar_proceso`, su dueño).
pub fn ejecutar(args: &[String]) -> i32 {
    ejecutar_proceso(args)
}
