//! Marco común de las herramientas MCP del motor (decisión D-97).
//!
//! Una herramienta es UNA función dueña de su orquestación: valida sus argumentos con los
//! mensajes de Node, pide al almacén, a la captura, al recall y al formato lo que necesita (no
//! reimplementa sus reglas) y compone la respuesta. Recibe un [`Contexto`] explícito (almacén por
//! tramos, quien embebe, entorno ya leído, ámbito y presupuesto de la sesión, comprobación de
//! ficheros) y devuelve una [`Respuesta`] y unos [`Efectos`] (registro y canario) que escribe el
//! llamador. No hay globales ni lecturas del entorno o del reloj por su cuenta: el instante de la
//! llamada llega en el contexto (`Contexto::ahora`) y la zona horaria en el entorno.
//!
//! Reglas de escritura: todo lo que escribe va dentro de UNA `Almacen::escribir`; embeber se hace
//! ANTES, fuera del almacén (en el demonio, fuera de su cerrojo). Si embeber falla, no se escribió
//! nada.
//!
//! El despacho es un `enum` con un `match` sin comodín ([`Herramienta`]): una herramienta nueva no
//! compila hasta tener su rama. Un nombre que no está en el enum ([`Herramienta::desde_nombre`]
//! devuelve `None`) recibe `not_implemented` del demonio; de las 19 anunciadas, 18 están dentro; `get_adn` no toca la base y la sirve el
//! demonio (`demonio/metodos/herramienta.rs`).
//!
//! Familias, una por fichero: [`recall`], [`captura`] (`remember`, `correct`), [`ciclo`] (`forget`,
//! `supersede`, `unsupersede`, `mark_useful`, `propose_reflection`), [`consulta`]
//! (`list_memories`, `stats`, `repair`, `health`) y [`agenda`] (`pending`, `handoff` y las cuatro de preferencias).
//!
//! [`efecto`] es el dueño de «esta herramienta escribe» y de lo que se deriva (tope de espera del
//! cliente y consejo al agotarse).
//!
//! Puerta pública: [`Herramienta`], [`ejecutar`], [`efecto_de`], y la de [`contexto`], [`entorno`],
//! [`respuesta`] y [`argumentos`].

pub mod agenda;
pub mod argumentos;
pub mod captura;
pub mod ciclo;
pub mod consulta;
pub mod contexto;
pub mod efecto;
pub mod entorno;
pub mod recall;
pub mod respuesta;

#[cfg(test)]
pub(crate) mod diferencial;

pub use contexto::{
    Base, Colmena, Contexto, Efectos, EventoCanario, FuenteDeDocumento, PreguntaEnVuelo,
    PresupuestoAuto, SesionDeRender, SinColmena, SinEmbebedor,
};
pub use efecto::{efecto_de, Efecto};
pub use entorno::EntornoHerramientas;
pub use respuesta::Respuesta;

use crate::json::Valor;

/// Las herramientas portadas al marco.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Herramienta {
    /// `recall`.
    Recall,
    /// `remember`.
    Remember,
    /// `correct`.
    Correct,
    /// `list_memories`.
    ListMemories,
    /// `stats`.
    Stats,
    /// `repair`.
    Repair,
    /// `health`.
    Health,
    /// `forget`.
    Forget,
    /// `supersede`.
    Supersede,
    /// `unsupersede`.
    Unsupersede,
    /// `mark_useful`.
    MarkUseful,
    /// `propose_reflection`.
    ProposeReflection,
    /// `get_preferences`.
    GetPreferences,
    /// `set_preference`.
    SetPreference,
    /// `edit_preference`.
    EditPreference,
    /// `delete_preference`.
    DeletePreference,
    /// `pending`.
    Pending,
    /// `handoff`.
    Handoff,
}

impl Herramienta {
    /// Todas, en el orden de la tabla de Node.
    pub const TODAS: [Herramienta; 18] = [
        Herramienta::Recall,
        Herramienta::Remember,
        Herramienta::Forget,
        Herramienta::Supersede,
        Herramienta::Unsupersede,
        Herramienta::Correct,
        Herramienta::ListMemories,
        Herramienta::Stats,
        Herramienta::Health,
        Herramienta::Repair,
        Herramienta::MarkUseful,
        Herramienta::ProposeReflection,
        Herramienta::GetPreferences,
        Herramienta::SetPreference,
        Herramienta::EditPreference,
        Herramienta::DeletePreference,
        Herramienta::Pending,
        Herramienta::Handoff,
    ];

    /// El nombre MCP.
    #[warn(clippy::wildcard_enum_match_arm)]
    pub fn nombre(self) -> &'static str {
        match self {
            Herramienta::Recall => "recall",
            Herramienta::Remember => "remember",
            Herramienta::Correct => "correct",
            Herramienta::ListMemories => "list_memories",
            Herramienta::Stats => "stats",
            Herramienta::Repair => "repair",
            Herramienta::Health => "health",
            Herramienta::Forget => "forget",
            Herramienta::Supersede => "supersede",
            Herramienta::Unsupersede => "unsupersede",
            Herramienta::MarkUseful => "mark_useful",
            Herramienta::ProposeReflection => "propose_reflection",
            Herramienta::GetPreferences => "get_preferences",
            Herramienta::SetPreference => "set_preference",
            Herramienta::EditPreference => "edit_preference",
            Herramienta::DeletePreference => "delete_preference",
            Herramienta::Pending => "pending",
            Herramienta::Handoff => "handoff",
        }
    }

    /// La herramienta portada con ese nombre, o `None` si no lo está.
    pub fn desde_nombre(nombre: &str) -> Option<Herramienta> {
        Herramienta::TODAS
            .into_iter()
            .find(|h| h.nombre() == nombre)
    }
}

/// Ejecuta `h` con sus argumentos (`args ?? {}` de Node: sin argumentos, un objeto vacío).
///
/// El `match` sobre [`Herramienta`] no lleva comodín (lint `wildcard_enum_match_arm` aquí y en
/// [`Herramienta::nombre`]): una herramienta nueva no compila hasta tener su rama. El lint va en
/// estas dos funciones y no en el módulo porque este abarca las herramientas hijas, donde un `_`
/// sobre un enum ajeno (`Valor`, `Rango`) es legítimo.
#[warn(clippy::wildcard_enum_match_arm)]
pub fn ejecutar<B: Base>(
    h: Herramienta,
    cx: &mut Contexto<'_, B>,
    args: Option<&Valor>,
) -> Respuesta {
    let vacio = Valor::Objeto(crate::json::Objeto::new());
    let args = args.unwrap_or(&vacio);
    match h {
        Herramienta::Recall => recall::recall(cx, args),
        Herramienta::Remember => captura::remember(cx, args),
        Herramienta::Correct => captura::correct(cx, args),
        Herramienta::ListMemories => consulta::list_memories(cx, args),
        Herramienta::Stats => consulta::stats(cx, args),
        Herramienta::Repair => consulta::repair(cx, args),
        Herramienta::Health => consulta::health(cx, args),
        Herramienta::Forget => ciclo::forget(cx, args),
        Herramienta::Supersede => ciclo::supersede(cx, args),
        Herramienta::Unsupersede => ciclo::unsupersede(cx, args),
        Herramienta::MarkUseful => ciclo::mark_useful(cx, args),
        Herramienta::ProposeReflection => ciclo::propose_reflection(cx, args),
        Herramienta::GetPreferences => agenda::get_preferences(cx, args),
        Herramienta::SetPreference => agenda::set_preference(cx, args),
        Herramienta::EditPreference => agenda::edit_preference(cx, args),
        Herramienta::DeletePreference => agenda::delete_preference(cx, args),
        Herramienta::Pending => agenda::pending(cx, args),
        Herramienta::Handoff => agenda::handoff(cx, args),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn nombres_de_ida_y_vuelta_y_todas_anunciadas() {
        for h in Herramienta::TODAS {
            assert_eq!(Herramienta::desde_nombre(h.nombre()), Some(h));
            assert!(crate::demonio::herramientas::existe(h.nombre()).unwrap());
        }
        assert_eq!(Herramienta::desde_nombre("doctor"), None);
    }
}
