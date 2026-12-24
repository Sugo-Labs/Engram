//! El demonio visto desde fuera (arrancar, parar, reiniciar y consultar su estado) y la entrada de
//! arranque al iniciar sesión que registraban versiones anteriores, que el motor ya no crea: solo
//! la reconoce y la quita.
//!
//! Todo lo que toca el mundo pasa por [`Sistema`]: en producción, [`SistemaReal`]; en las pruebas,
//! un doble que anota lo que se le pide.
//!
//! Un módulo por cometido:
//!
//! - [`ciclo`]: dueño de parar de verdad (esperar a que el demonio salga) y de arrancar comprobado.
//! - [`mando`]: el demonio de una instalación para quien sustituye su ejecutable.
//! - [`contrato`]: el trait [`EntradaDeArranque`], el estado y el único despacho por sistema
//!   ([`crear`]).
//! - [`windows`], [`linux`], [`macos`]: la entrada de cada sistema.
//! - [`definicion`]: lo que hay que saber de la instalación que se mira.
//! - [`sistema`] y [`sistema_real`]: la frontera y su implementación de producción.
//! - `registro_windows` (solo Windows): lectura y escritura de valores de texto del registro con
//!   la API en UTF-16 (la lectura la usa [`SistemaReal`]; el resto, el PATH del usuario que deja el
//!   instalador).
//! - [`proceso`]: adaptador de `crate::proceso` (lanzar con tope) a [`sistema::Ejecucion`].
//! - [`mensaje`]: lo que cada operación cuenta al usuario, como datos.
//! - [`informe`]: el informe de `status` (texto y JSON).
//! - [`entorno`]: del proceso en marcha a una entrada lista (única pieza que lee el entorno).
//! - [`consola`]: `engram servicio <orden>`.
//!
//! Puerta pública: [`ejecutar_proceso`], [`EntradaDeArranque`], [`Sistema`], [`Definicion`],
//! [`PlataformaServicio`], [`crear`].

pub mod ciclo;
pub mod consola;
pub mod contrato;
pub mod definicion;
#[cfg(test)]
pub(crate) mod doble;
pub mod entorno;
pub mod informe;
pub mod linux;
pub mod macos;
pub mod mando;
pub mod mensaje;
pub mod proceso;
#[cfg(windows)]
pub(crate) mod registro_windows;
pub mod sistema;
pub mod sistema_real;
pub mod windows;

pub use ciclo::AlNoCerrar;
pub use consola::{ejecutar_con, ejecutar_proceso};
pub use contrato::{crear, estado, EntradaDeArranque, Estado, PlataformaServicio, Registro};
pub use definicion::Definicion;
pub use mando::Mando;
pub use mensaje::{Emisor, Mensaje, Nivel};
pub use sistema::{
    demonio_sigue_vivo, pid_declarado, Cerrojo, Ejecucion, Espera, LecturaRegistro, Sistema,
};
pub use sistema_real::SistemaReal;
