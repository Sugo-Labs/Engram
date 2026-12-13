//! Todo lo de la GPU NVIDIA del motor: la generación de PTX ([`ptx`]), la carga en marcha de la
//! biblioteca del controlador (`carga`) y su envoltorio seguro (`controlador`), el reempaquetado de
//! pesos (`pesos`), las tablas numéricas en vídeo (`tablas`) y los lanzamientos con validación de
//! formas (`operaciones`: producto con sus tres epílogos, cuantización y suma del residuo con
//! norma; `atencion`: la atención por parejas; `filas`: la reunión de filas) y el marcador de
//! avería del proceso (`averia`, G-7). La vía GPU del reranker vive en `reranker::red_gpu`.
//!
//! `unsafe`: SOLO en `carga.rs` (abrir la biblioteca, resolver símbolos y convertirlos a
//! punteros a función) y en `controlador/` (cada llamada al controlador y los punteros crudos
//! de copias y argumentos). Es una excepción explícita a la regla de `gguf.rs` de no meter FFI
//! al sistema en la ruta de inferencia, autorizada por la decisión 1 del dueño (hablar
//! directamente con el controlador que ya tiene el usuario).
//!
//! Puerta pública: [`reempaquetar`], [`PesosQ8`], [`PesosGpu`], [`NormaGpu`], [`ActQ8Gpu`],
//! [`ProductoQ8`], [`CuantizarQ8`], [`ResiduoNorma`], [`AtencionGpu`], [`TablaParejas`],
//! [`ReunirFilas`], [`IndicesFilas`], [`TablasGpu`], [`marcar_averiada`], [`averiada`], [`sondear`], [`Contexto`], [`Modulo`], [`Funcion`], [`AtributoFuncion`],
//! [`Bufer`], [`Elemento`], [`Arg`], [`fallos_al_liberar`] y [`ptx`].

mod activaciones;
mod atencion;
mod averia;
mod carga;
mod controlador;
mod filas;
mod operaciones;
mod pesos;
#[cfg(test)]
pub(crate) mod pruebas;
#[cfg(test)]
mod pruebas_atencion;
#[cfg(test)]
mod pruebas_cuantizar;
#[cfg(test)]
mod pruebas_filas;
#[cfg(test)]
mod pruebas_norma;
#[cfg(test)]
mod pruebas_piezas;
#[cfg(test)]
mod pruebas_producto;
#[cfg(test)]
mod pruebas_producto_gelu;
pub mod ptx;
#[cfg(test)]
pub(crate) mod referencia;
mod tablas;

pub use activaciones::ActQ8Gpu;
pub use atencion::{AtencionGpu, TablaParejas};
#[cfg(test)]
pub(crate) use averia::rearmar;
pub use averia::{averiada, marcar_averiada};
pub use controlador::{
    fallos_al_liberar, sondear, Arg, AtributoFuncion, Bufer, Contexto, Elemento, Funcion, Modulo,
};
pub use filas::{IndicesFilas, ReunirFilas};
pub use operaciones::{CuantizarQ8, ProductoQ8, ResiduoNorma};
pub use pesos::{reempaquetar, NormaGpu, PesosGpu, PesosQ8};
pub use tablas::TablasGpu;
