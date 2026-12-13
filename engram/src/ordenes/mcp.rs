//! `engram mcp`: servidor MCP por entrada/salida estándar.
//!
//! Lo lanza el cliente MCP del IDE y lo mantiene vivo; stdout es protocolo puro y stderr
//! solo lleva diagnósticos (con `ENGRAM_DEBUG_CONNECTION=1`) y el fallo fatal de arranque.

use engram_motor::mcp;

/// Sirve MCP hasta que el cliente cierra la entrada. Código 0 al cerrarse limpio; 1 si ni
/// siquiera pudo empezar (sin raíz de instalación o sin aleatorios del sistema); 2 ante un
/// argumento (nada se arranca).
pub fn ejecutar(args: &[String]) -> i32 {
    if let Err(codigo) = mcp::GRAMATICA.leer_en_proceso(args) {
        return codigo;
    }
    match mcp::servir_proceso() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("engram mcp: {e}");
            1
        }
    }
}
