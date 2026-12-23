//! Salida a red del motor: el ÚNICO dueño de hablar con otra máquina.
//!
//! Sin crates (decisión del dueño): TLS del sistema por FFI propia y HTTP/1.1 y WebSocket propios.
//! Un dueño por regla:
//! - [`url`]: partir una URL y resolver una referencia relativa.
//! - [`conexion`]: abrir la conexión (TCP llano o TLS según el esquema) con sus plazos.
//! - [`tls`]: TLS de cliente del sistema (SChannel, `libssl` en ejecución, Secure Transport).
//! - [`http`]: cliente HTTP/1.1 (peticiones a memoria y descargas en flujo).
//! - [`descarga`]: dejar un fichero completo y comprobado en su sitio (parcial reanudable, huella).
//! - [`websocket`]: cliente WebSocket (RFC 6455).
//!
//! HTTP y WebSocket son genéricos sobre [`Flujo`]: no saben de plataforma ni de TLS, se prueban
//! sobre TCP llano en bucle local y el TLS se les inyecta para `https://` y `wss://`.
//!
//! Limitaciones: sin proxy, sin HTTP/2, sin compresión, sin nombres internacionalizados, una
//! petición por conexión (`Connection: close`).

pub mod conexion;
pub mod descarga;
pub(crate) mod espera;
mod flujo;
pub(crate) mod freno;
pub mod http;
mod lector;
pub mod tls;
pub mod url;
pub mod websocket;

pub use conexion::{Conexion, ErrorConexion, Plazos};
pub use flujo::Flujo;
pub use url::{codificar_componente, ErrorUrl, Esquema, Url};
