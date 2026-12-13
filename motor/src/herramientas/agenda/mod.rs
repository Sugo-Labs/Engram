//! Herramientas de la agenda: memoria prospectiva (`pending`), capa efímera (`handoff`) y
//! preferencias del usuario (`get_preferences`, `set_preference`, `edit_preference`,
//! `delete_preference`). Una familia por fichero; ninguna guarda reglas propias: piden al almacén
//! (`almacen::pendientes`), al render (`formato::agenda`, `formato::preferencias`) y dejan en los
//! [`super::Efectos`] lo que escribe quien llama (espejo de preferencias, reloj de toques).
//!
//! Puerta pública: [`pending`], [`handoff`], [`get_preferences`], [`set_preference`],
//! [`edit_preference`], [`delete_preference`].

mod handoff;
mod pendientes;
mod preferencias;

pub use handoff::handoff;
pub use pendientes::pending;
pub use preferencias::{
    delete_preference, edit_preference, editar, eliminar, get_preferences, guardar, set_preference,
    Edicion, ErrorEdicion, Guardada,
};
