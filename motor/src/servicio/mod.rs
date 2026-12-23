//! Servicio de arranque del demonio por usuario en Windows, Linux y macOS, y las órdenes de
//! arrancar, parar, reiniciar y consultar su estado. Porte de `bin/service.js` y de
//! `src/daemon/servicio/` (`base`, `fabrica`, `ServicioWindows`, `ServicioLinux`, `ServicioMac`).
//!
//! Dos mitades que no se mezclan:
//!
//! - CALCULAR (puro, sin tocar nada): [`windows::artefactos`], [`linux::artefactos`] y
//!   [`macos::artefactos`] devuelven el texto y la ruta de lo que se instala (valor del registro,
//!   lanzador VBS, unidad de systemd, plist). Se prueban en cualquier sistema, byte a byte contra
//!   los que genera Node.
//! - APLICAR: las operaciones de [`Servicio`] solo tocan el sistema por la frontera estrecha
//!   [`Sistema`] (escribir ficheros, lanzar `reg`/`systemctl`/`launchctl`, hablar con el demonio).
//!   En producción es [`SistemaReal`]; en las pruebas, un doble que anota lo que se le pide.
//!
//! La ORDEN que lanza el supervisor es un parámetro ([`OrdenLanzada`]): `<raíz>/bin/engram
//! demonio`, que elige `rutas::demonio` (D-722) para cualquier raíz.
//!
//! Un módulo por cometido:
//!
//! - [`definicion`]: qué es un servicio (orden, rutas) y `path.join` de Node.
//! - [`ciclo`]: dueño de parar de verdad (esperar a que el demonio salga) y de arrancar comprobado.
//! - [`mando`]: por qué camino (supervisor o tubería) se para y arranca el demonio de una instalación.
//! - [`contrato`]: el trait [`Servicio`], el estado y el único despacho por sistema ([`crear`]).
//! - [`windows`], [`linux`], [`macos`]: artefactos y operaciones de cada sistema.
//! - [`sistema`] y [`sistema_real`]: la frontera y su implementación de producción.
//! - `registro_windows` (solo Windows): lectura y escritura de valores de texto del registro con
//!   la API en UTF-16 (la lectura la usa [`SistemaReal`]; el resto, el PATH del usuario que deja el
//!   instalador).
//! - [`proceso`]: adaptador de `crate::proceso` (lanzar con tope) a [`sistema::Ejecucion`].
//! - [`mensaje`]: lo que cada operación cuenta al usuario, como datos.
//! - [`informe`]: el informe de `status` (texto y JSON).
//! - [`entorno`]: del proceso en marcha a un servicio listo (única pieza que lee el entorno).
//! - [`consola`]: `engram servicio <orden>`.
//!
//! Puerta pública: [`ejecutar_proceso`], [`Servicio`], [`Sistema`], [`Definicion`], [`OrdenLanzada`],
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

pub use consola::{ejecutar_con, ejecutar_proceso};
pub use contrato::{crear, Estado, PlataformaServicio, Registro, Servicio};
pub use definicion::{Definicion, OrdenLanzada};
pub use mando::Mando;
pub use mensaje::{Emisor, Mensaje, Nivel};
pub use sistema::{demonio_sigue_vivo, pid_declarado, Ejecucion, Espera, LecturaRegistro, Sistema};
pub use sistema_real::SistemaReal;
