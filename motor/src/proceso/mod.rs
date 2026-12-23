//! Procesos del sistema: lanzar programas con tope de tiempo y conocer, vigilar y terminar procesos
//! por su identidad. Dueño ÚNICO de todo lo que toca procesos: los demás módulos lo piden aquí y
//! solo traducen el resultado a sus tipos (antes había un `taskkill` suelto en el servicio y la
//! pregunta «¿vive?» se resolvía lanzando `tasklist` o `kill`).
//!
//! Troceado por responsabilidad, con una sola puerta (esta):
//!
//! - `lanzador`: lanzar un programa con tope y recoger su salida.
//! - `vida`: [`Proceso`] (PID más instante de arranque, la identidad que sobrevive a la reutilización
//!   de PID) y la pregunta «¿sigue vivo?».
//! - `ancestros`: la cadena padre, abuelo… del proceso actual.
//! - `vigia`: un hilo que avisa cuando muere alguno de unos procesos, sin espera activa.
//! - `listado`: los procesos en marcha con su línea de órdenes.
//! - `terminar`: terminar un proceso y confirmar que ha muerto.
//! - `sistema_windows` / `sistema_unix`: la frontera con el sistema (FFI escrita a mano, sin
//!   crates); es lo único de este módulo con `unsafe`.
//!
//! Puerta pública: [`lanzar`], [`lanzar_linea_cmd`] (solo Windows), [`lanzar_visible`],
//! [`Resultado`], [`Desenlace`], [`Proceso`], [`identificar`], [`sigue_vivo`],
//! [`sigue_vivo_proceso`], [`ancestros`],
//! [`Vigia`], [`ProcesoConOrden`], [`listar`], [`padre_de`], [`terminar`].

mod ancestros;
mod lanzador;
mod listado;
#[cfg(unix)]
mod sistema_unix;
#[cfg(windows)]
mod sistema_windows;
mod terminar;
mod vida;
mod vigia;

#[cfg(test)]
pub(crate) mod pruebas_hijos;

pub use ancestros::ancestros;
#[cfg(windows)]
pub use lanzador::lanzar_linea_cmd;
pub use lanzador::{lanzar, lanzar_visible, Desenlace, Resultado};
pub use listado::{listar, padre_de, ProcesoConOrden};
// Para probar el reconocimiento del relevo con líneas reales de `ps` sin un Mac.
#[cfg(test)]
pub(crate) use listado::procesos_de_ps;
pub use terminar::terminar;
pub use vida::{identificar, sigue_vivo, sigue_vivo_proceso, Proceso};
pub use vigia::Vigia;

/// Impide que los hijos que lance este proceso hereden, además de lo que se les dé, sus propias
/// entradas y salidas estándar. Se llama antes de lanzar cualquiera, no solo los residentes.
///
/// En Windows `CreateProcess` pasa al hijo TODO manejador heredable, no solo los tres estándar que se
/// le asignan, y este se lo pasa a los suyos: un demonio lanzado por un nieto retendría la salida del
/// abuelo y quien la lea esperaría su fin de fichero hasta que el demonio muriera. El hijo que hereda
/// a propósito (`Stdio::inherit`) no lo nota: la biblioteca estándar le da un duplicado.
///
/// En Unix no hace falta: el hijo reemplaza los descriptores 0, 1 y 2 y el resto son CLOEXEC.
pub(crate) fn aislar_estandar() {
    #[cfg(windows)]
    sistema_windows::aislar_estandar();
}
