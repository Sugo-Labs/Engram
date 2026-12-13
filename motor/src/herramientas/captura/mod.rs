//! Familia de CAPTURA: las herramientas que crean o corrigen el contenido de una memoria
//! (`remember`, `correct`). Las dos embeben fuera del almacén y escriben en una sola transacción.
//!
//! Puerta pública: [`remember`], [`correct`].

mod alta;
mod correct;
mod remember;

pub use correct::correct;
pub use remember::remember;
