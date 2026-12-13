//! Familia del CICLO DE VIDA: borrar (`forget`), relevar (`supersede`, `unsupersede`), marcar la
//! utilidad (`mark_useful`) y proponer clusters (`propose_reflection`). Ninguna embebe.
//!
//! Puerta pública: [`forget`], [`supersede`], [`unsupersede`], [`mark_useful`],
//! [`propose_reflection`].

mod marcas;
mod olvido;
mod reflexion;
mod relevo;

pub use marcas::mark_useful;
pub use olvido::forget;
pub use reflexion::propose_reflection;
pub use relevo::{supersede, unsupersede};
