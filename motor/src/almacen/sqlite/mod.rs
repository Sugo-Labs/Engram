//! Envoltorio seguro de la SQLite adoptada (FFI escrita a mano, sin crates).
//!
//! Reparto (especificación del almacén §3): `ffi` solo declara; `conexion`, `sentencia` y
//! `funcion` son los ÚNICOS con `unsafe` (cada bloque con su `SAFETY`, exigido por el `deny`
//! de abajo); `valor` es seguro. Todo el SQL del almacén son constantes `&'static str`: la
//! caché de sentencias no admite otra cosa.
//!
//! Puerta pública: [`Conexion`] (y sus enums), [`Sentencia`], [`Fila`], [`Valor`],
//! [`GuardaDeTransaccion`], [`ValorSql`], [`Ligable`], [`NumeroJs`], [`Nulo`] y [`FuncionUsuario`].

mod conexion;
// `pub(crate)` solo para que `error::ErrorSqlite::clase` lea los códigos de resultado: `ffi` no
// importa nada del crate (hoja), así que `error -> ffi` no cierra ningún ciclo de dependencias.
pub(crate) mod ffi;
mod funcion;
mod guarda;
mod sentencia;
mod valor;

#[cfg(test)]
mod pruebas;

pub use conexion::{
    comprobar_biblioteca, Conexion, ModoApertura, ModoPuntoControl, PuntoGuardado, Sincronizacion,
    TipoTransaccion, HILOS_FIJADOS, VERSION_FIJADA,
};
pub use funcion::FuncionUsuario;
pub use guarda::GuardaDeTransaccion;
pub use sentencia::{Fila, Sentencia};
pub use valor::{Ligable, Nulo, NumeroJs, Valor, ValorSql};
