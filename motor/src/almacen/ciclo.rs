//! SQL del ciclo de vida de las memorias (`Lifecycle.js`): supersesión, cadenas, hermanas y las
//! herramientas de mantenimiento (reflexión y contradicciones).
//!
//! Reparto por responsabilidad (un fichero cada una; aquí solo la puerta):
//! - `supersesion`: superseder, deshacer las automáticas y subir a la cabeza activa;
//! - [`cadena`]: cadena completa, predecesoras transitivas, ids de la cascada y borrado del árbol;
//! - `hermanas`: enlace `related_to`;
//! - `reflexion`: clusters densos de memorias para reflexión asistida;
//! - `contradicciones`: pares del mismo topic con trigger casi idéntico.
//!
//! Aquí vive el SQL, no la política: las reglas de cuándo superseder o qué hacer con un cluster son
//! del dominio (`motor::ciclo`, que pedirá los datos con estas funciones y nunca verá SQL).
//!
//! Qué cambia frente a Node (catálogo DA de la especificación §9.2): DA-4 (F-2), el borrado en
//! cascada es atómico ([`cadena::borrar_arbol`]); DA-2 en la similitud de las hermanas; DA-1 en
//! los desempates de vecinos; DA-12, la reflexión solo considera memorias con vector de trigger
//! (`reflexion`). Las contradicciones NO son un arreglo: reproducen el fallo F-10 de Node (DA-8,
//! pendiente).
//!
//! Puerta pública: todo lo que reexportan los submódulos.

mod cadena;
mod contradicciones;
mod hermanas;
mod reflexion;
mod supersesion;

pub use cadena::{
    borrar_arbol, cadena, ids_de_cascada, predecesoras, tiene_predecesora, Cadena, EslabonCadena,
};
pub use contradicciones::{
    buscar_contradicciones, ExtremoPar, OpcionesContradicciones, ParContradictorio,
    ResultadoContradicciones,
};
pub use hermanas::{enlazar_hermanas, ResultadoHermanas};
pub use reflexion::{
    reflexionar, Ancla, Cluster, OpcionesReflexion, ResultadoReflexion, MENSAJE_SIN_VECTOR,
};
pub use supersesion::{
    cabeza_activa, deshacer_supersesion, superseder, CabezaActiva, ResultadoDeshacer,
    ResultadoSupersesion,
};
