//! Herramientas de la agenda: memoria prospectiva (`pending`), capa efímera (`handoff`) y
//! preferencias del usuario (`get_preferences` y `set_preference`). Una familia por fichero;
//! ninguna guarda reglas propias: piden al almacén (`almacen::pendientes`,
//! `almacen::preferencias`), al render (`formato::agenda`, `formato::preferencias`) y dejan en los
//! [`super::Efectos`] lo que escribe quien llama (espejo de preferencias, reloj de toques).
//!
//! Puerta pública: [`pending`], [`handoff`], [`get_preferences`] y [`set_preference`].

mod handoff;
pub(crate) mod pendientes;
mod preferencias;
mod propuesta;

pub use handoff::handoff;
pub use pendientes::pending;
pub use preferencias::get_preferences;
pub use propuesta::set_preference;

#[cfg(test)]
mod pruebas;
#[cfg(test)]
mod pruebas_pendientes;
