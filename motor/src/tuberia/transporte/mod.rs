//! Transporte por plataforma: una única estructura `Conexion` con la misma puerta
//! en Windows (tubería con nombre superpuesta) y en Unix (socket de dominio Unix).
//!
//! Por qué `cfg` y no un `trait`: el binario solo lleva una de las dos y no hay
//! despacho dinámico que pagar en cada lectura. Contrato común de `Conexion`:
//!
//! - `abrir(extremo, limite)`: conecta o falla con `sin_daemon` (`timeout` si sigue ocupada).
//! - `leer(destino, limite)`: `Ok(0)` es fin de la conexión.
//! - `escribir(datos, limite)`: todo o error.
//! - `cerrar()`: despierta y cancela lecturas y escrituras en curso, desde cualquier hilo.
//!
//! Lado servidor: [`Escucha`] abre el punto de conexión y entrega, de una en una, conexiones
//! ya aceptadas del MISMO tipo `Conexion` que usa el cliente. Así lectura, escritura y cierre
//! (la parte delicada: operaciones solapadas, cancelación, tiempos) son una sola implementación
//! para los dos lados.
//!
//! Un lector y un escritor pueden operar A LA VEZ sobre la misma conexión (el
//! motivo del diseño superpuesto de Windows); varios lectores o varios escritores se
//! serializan entre sí para no mezclar bytes de mensajes distintos.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
pub(crate) mod windows;

#[cfg(unix)]
pub use unix::{nadie_escucha, Conexion, ErrorEscucha, Escucha};
#[cfg(windows)]
pub use windows::{
    instancias_fallidas, nadie_escucha, Conexion, DescriptorUsuario, ErrorEscucha, Escucha,
};

/// Instancias de la tubería que no se pudieron preparar: en Unix no existe esa preparación.
#[cfg(unix)]
pub fn instancias_fallidas() -> u64 {
    0
}
