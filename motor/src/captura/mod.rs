//! Entrada de una captura: validación y saneado de lo que llega a `remember` y a las consultas
//! por id, común a los transportes MCP y REST.
//!
//! Por qué un módulo aparte del almacén: nada de aquí toca la base de datos ni el modelo; son las
//! partes PURAS de `src/validators.js` y `src/sanitize.js`. Quien reciba un tool-call las llama
//! antes de escribir. (El inventario inicial del traspaso las asignaba al almacén; se separan para
//! que el almacén, pendiente de decisión, no las arrastre.)
//!
//! Puerta pública: [`afirmar_entero_positivo`], [`afirmar_texto_no_vacio`] (en [`validadores`]);
//! [`tiene_fuga`], [`sanear_carga_de_memoria`], [`Saneado`] (en [`saneado`]); [`revisar`] y
//! [`Lint`] (en [`lint`], el lint de calidad de `remember`); [`extraer_ancla`] (en [`ancla`]).

pub mod ancla;
pub mod lint;
pub mod saneado;
pub mod validadores;

pub use ancla::extraer_ancla;
pub use lint::{revisar, Lint};
pub use saneado::{sanear_carga_de_memoria, tiene_fuga, Saneado};
pub use validadores::{afirmar_entero_positivo, afirmar_texto_no_vacio};
