//! Errores tipados del motor: un enum por cometido, sin enum común.
//!
//! Por qué no uno solo: un `Error` global obligaría a cada llamador a manejar
//! variantes que su módulo jamás produce (p. ej. quien solo lee JSON no tiene
//! nada que hacer con un fallo del generador aleatorio). Todos son `Clone` y
//! guardan texto, no `io::Error`, para poder cachearse y compararse en pruebas.
//!
//! Puerta pública: [`ErrorJson`], [`MotivoJson`], [`ErrorCifra`], [`ErrorFirma`], [`ErrorClave`], [`ErrorAead`], [`ErrorNoise`], [`ErrorJwt`], [`ErrorRutas`],
//! [`ErrorConfig`], [`ErrorTuberia`], [`ErrorRegex`], [`ErrorHook`], [`ErrorCaptura`],
//! [`ErrorOpcionRecall`], [`ErrorEscrituraEnv`],
//! [`ErrorListado`], [`ErrorRecursos`], [`ErrorServicioEnv`], [`ErrorTranscripts`], [`ErrorMcp`],
//! [`ErrorDemonio`], [`ErrorServicio`],
//! [`ErrorInferencia`], [`ErrorPtx`], [`ErrorGpu`] (con [`ErrorCuda`]), [`ErrorModelo`] (lo
//! común de los modelos, también como
//! `inferencia::ErrorModelo`), [`ErrorEmbeddings`], [`ErrorReranker`], [`ErrorSqlite`] (con
//! [`ClaseSqlite`] y [`TipoRestriccion`]), [`ErrorVec0`], [`MotivoVector`], [`MotivoCapas`],
//! [`MotivoMarcas`], [`MotivoPreferencias`] y [`ErrorAlmacen`].
//!
//! Reparto: un submódulo por familia (cada uno documenta por qué agrupa lo que agrupa) y este
//! `mod.rs` solo los reexporta con los mismos nombres de siempre, de modo que ningún
//! `use crate::error::X` del resto del crate cambia.

mod almacen;
mod captura;
mod cifra;
mod entorno;
mod gpu;
mod hooks;
mod ipc;
mod json;
mod modelos;
mod preferencias;
mod servicio;

pub use almacen::*;
pub use captura::*;
pub use cifra::*;
pub use entorno::*;
pub use gpu::*;
pub use hooks::*;
pub use ipc::*;
pub use json::*;
pub use modelos::*;
pub use preferencias::*;
pub use servicio::*;
