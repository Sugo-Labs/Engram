//! Servidor MCP de Engram (`engram mcp`): porte de `src/server.js`.
//!
//! Servidor MCP por entrada/salida estándar (JSON-RPC 2.0, un mensaje por línea) que es un
//! relé fino hacia el demonio: no abre la base de datos ni carga el modelo. Reproduce lo que
//! hacía el servidor de Node con el SDK oficial, que es lo que ven los clientes; donde
//! discrepan, manda Node. Un módulo por cometido:
//!
//! - [`mensaje`]: línea de bytes a mensaje JSON-RPC y construcción de respuestas.
//! - [`esquemas`]: validación de los `params` de cada método, con el texto de error del SDK.
//! - [`negociacion`]: `initialize` (versiones de protocolo, capacidades, identidad).
//! - [`prompts`]: prompts servidos desde los `SKILL.md` del repositorio.
//! - [`orden`]: orden de envío al demonio de las peticiones lanzadas sin esperar.
//! - [`rele`]: conexión con el demonio, reconexión y aviso de lista de herramientas cambiada.
//! - [`salida`]: escritura serializada de los mensajes salientes.
//! - [`servidor`]: el bucle que lo une todo.
//!
//! Sin demonio no hay modo directo (decisiones D-2 y D-3 de `MIGRACION.md`): el servidor
//! contesta con un error claro y reintenta en la petición siguiente.
//!
//! Puerta pública: [`servir_proceso`] (la orden `engram mcp`) y [`servir`] (cualquier
//! entrada y salida: las pruebas y cualquier otro anfitrión del servidor).

pub mod esquemas;
pub mod mensaje;
pub mod negociacion;
pub mod orden;
pub mod prompts;
pub mod rele;
pub mod salida;
pub mod servidor;

pub use salida::Salida;
pub use servidor::servir;

use crate::argumentos::Gramatica;
use crate::config::Config;
use crate::error::ErrorMcp;
use crate::hooks::Contexto;
use crate::rutas::Rutas;
use std::sync::Arc;

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda. No admite nada: el
/// cliente MCP lanza `engram mcp` tal cual lo registró el instalador, y lo desconocido se rechaza
/// antes de arrancar un servidor que nadie esperaría.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "mcp",
    "servidor MCP por entrada/salida estándar (relé hacia el demonio)",
)
.con_detalle(
    "Lo lanza el cliente MCP del IDE y lo mantiene vivo; stdout es protocolo puro y stderr solo lleva
diagnósticos (con ENGRAM_DEBUG_CONNECTION=1) y el fallo fatal de arranque.",
);

/// Sirve MCP por la entrada y salida estándar del proceso hasta que el cliente cierra la
/// entrada. Carga el `.env` de la raíz de instalación sin pisar el entorno, como hacía
/// `server.js` antes de importar nada: el cliente MCP lo lanza desde un directorio que no
/// controlamos.
///
/// # Errors
///
/// [`ErrorMcp::Rutas`] si no se encuentra la raíz de instalación.
pub fn servir_proceso() -> Result<(), ErrorMcp> {
    let rutas = Rutas::detectar().map_err(ErrorMcp::Rutas)?;
    let mut ctx = Contexto::nuevo(Config::desde_proceso(), rutas);
    ctx.cargar_env();
    let salida = Arc::new(Salida::nueva(Box::new(std::io::stdout())));
    servir(&ctx, std::io::stdin().lock(), salida)
}
