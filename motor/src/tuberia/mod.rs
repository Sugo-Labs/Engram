//! Cliente de la tubería local del demonio (`engramd`): la pieza común de los hooks,
//! el servidor MCP y la consola. Porte de `src/daemon/cliente.js`, `handshake.js`
//! y `rutas-ipc.js`; el contrato es `docs/daemon-ipc.md` y está CONGELADO.
//!
//! Un módulo por cometido, sin capas de indirección (de la llamada al transporte hay
//! tres saltos: [`Cliente`] -> [`Sesion`] -> `Conexion`):
//!
//! - [`compat_node`]: semántica de `path.resolve`/`basename`/`dirname`/`trim` de Node.
//! - [`usuario`]: nombre de usuario del sistema (FFI), igual que `os.userInfo()`.
//! - [`extremo`]: nombre de la tubería o del socket y ruta del token.
//! - [`ambito`]: `client_scope` del proceso llamante (`resolveProjectScope`).
//! - [`marco`]: líneas JSON sobre un flujo de bytes (reutilizable por el servidor).
//! - [`saludo`]: autenticación mutua con HMAC (reutilizable por el servidor).
//! - `transporte`: tubería con nombre superpuesta en Windows, socket Unix en el resto.
//! - [`sesion`]: una conexión autenticada, mapa de pendientes e hilo lector.
//! - [`arranque`]: lanzamiento desligado del demonio (qué demonio lo decide `rutas::demonio`: D-722).
//! - [`cliente`]: descubrimiento, reconexión y política de reintentos.
//!
//! Uso típico:
//!
//! ```no_run
//! use engram_motor::json::{Objeto, Valor};
//! use engram_motor::tuberia::{Cliente, Opciones, TipoCliente};
//!
//! let opciones = Opciones::nuevas("/ruta/a/memories.db", TipoCliente::Hook);
//! let cliente = Cliente::conectar(opciones)?;
//! let herramientas = cliente.llamar_por_defecto("admin.tools", Valor::Objeto(Objeto::new()))?;
//! cliente.cerrar();
//! # Ok::<(), engram_motor::error::ErrorTuberia>(())
//! ```

pub mod ambito;
pub mod arranque;
pub mod cliente;
pub mod compat_node;
pub mod extremo;
pub mod marco;
pub mod saludo;
pub mod sesion;
pub mod transporte;
pub mod usuario;

pub use ambito::{ambito_del_proceso, resolver_ambito};
pub use cliente::{
    Cliente, LlaveDemonio, Opciones, TIEMPO_CONEXION, TIEMPO_ESCRITURA, TIEMPO_LLAMADA,
    TIEMPO_PRIMERA_LLAMADA,
};
pub use compat_node::{ContextoRutas, Plataforma};
pub use sesion::{Aviso, Sesion, TipoCliente};
