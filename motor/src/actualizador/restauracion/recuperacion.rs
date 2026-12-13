//! Recuperación de una restauración de la base cortada a medias: función PURA ([`decidir`]) que,
//! con el paso anotado en el diario y lo observado en disco
//! ([`crate::almacen::esquema::restauracion::Observacion`]), devuelve un [`Plan`]. Misma línea que
//! la del intercambio: la decisión se prueba en tabla sin disco y el ejecutor es fino.
//!
//! Reglas:
//! - El resultado es SIEMPRE una base completa: la de antes (se deshace) o la copia (se completa),
//!   nunca una mezcla. Antes de que el temporal esté en su sitio se deshace; con el temporal
//!   colocado (o intacto y listo para colocar) se completa.
//! - No se borra nada apartado: deshacer DEVUELVE lo apartado a su sitio. Lo único que se borra
//!   es el temporal (una copia de la copia, que sigue en `pre-<versión>/`).
//! - Lo que el protocolo no puede producir se informa y no se toca.
//!
//! Puerta pública: [`Plan`], [`Accion`], [`Desenlace`], [`Anomalia`].

use crate::actualizador::diario::{Fase, Origen, PasoRestauracion, Restauracion};
use crate::almacen::esquema::restauracion::Observacion;

/// Un paso de una restauración o de su recuperación (lo ejecuta `super::ejecutar`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accion {
    /// Anotar esta fase en el diario (antes de la acción que anuncia).
    Anotar(Fase),
    /// Copiar la copia previa al temporal y verificarlo (solo al restaurar).
    CopiarATemporal,
    /// Apartar la base y sus laterales (solo al restaurar).
    Apartar,
    /// Renombrar el temporal a la base.
    Colocar,
    /// Devolver lo apartado a su sitio.
    Devolver,
    /// Borrar el temporal.
    BorrarTemporal,
}

/// Adónde lleva un plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desenlace {
    /// La base vuelve a ser la de antes; el diario, en la fase de origen.
    Deshecha,
    /// La base es la copia restaurada; el diario, en `restaurando` paso `hecha`.
    Completada,
}

impl std::fmt::Display for Desenlace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Deshecha => "la base vuelve a ser la de antes",
            Self::Completada => "la base pasa a ser la copia restaurada",
        })
    }
}

/// Por qué no se toca nada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Anomalia {
    /// El diario existe pero no se entiende: «no sé».
    DiarioIlegible,
    /// El conservado de la restauración no tiene copia anotada (el diario no lo permite: un
    /// fichero manipulado).
    SinCopiaAnotada,
    /// Ni la base ni su apartado están: no hay qué devolver.
    SinBase,
    /// Lo apartado no está cuando ya debía estarlo.
    SinApartado,
    /// Un estado que el protocolo no produce (la base y su apartado a la vez, un sitio de vuelta
    /// ocupado, un lateral donde ya no debía haberlo, una base que no es la copia...).
    Incoherente,
}

impl std::fmt::Display for Anomalia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let texto = match self {
            Self::DiarioIlegible => "el diario de actualización no se entiende",
            Self::SinCopiaAnotada => "la restauración en curso no tiene copia previa anotada",
            Self::SinBase => "no están ni la base ni su apartado",
            Self::SinApartado => "falta la base apartada que debía estar",
            Self::Incoherente => "la base y sus apartados no están como la restauración los dejó",
        };
        write!(f, "{texto}")
    }
}

/// Qué hacer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Nada: no hay restauración a medias (o ya está hecha y lo que falta es del intercambio).
    Nada,
    /// Aplicar estas acciones, que llevan a este desenlace.
    Reparar {
        /// Acciones en orden.
        acciones: Vec<Accion>,
        /// Adónde llevan.
        desenlace: Desenlace,
    },
    /// No se toca nada; se informa.
    Informar(Anomalia),
}

/// El plan en palabras para el usuario (sale en «recuperación inmediata: …»): el desenlace y cuántas
/// acciones lleva, no el volcado de depuración.
impl std::fmt::Display for Plan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Nada => f.write_str("no hay restauración a medias"),
            Self::Reparar {
                acciones,
                desenlace,
            } => {
                write!(f, "{desenlace} ({} acción(es))", acciones.len())
            }
            Self::Informar(anomalia) => write!(f, "no se toca nada: {anomalia}"),
        }
    }
}

/// La fase a la que vuelve el diario al deshacer.
fn origen(r: &Restauracion) -> Fase {
    match r.origen {
        Origen::Colocada => Fase::Colocado(r.op),
        Origen::Manual => Fase::Reposo,
    }
}

fn deshacer(r: &Restauracion, devolver: bool) -> Plan {
    let mut acciones = Vec::with_capacity(3);
    if devolver {
        acciones.push(Accion::Devolver);
    }
    acciones.push(Accion::BorrarTemporal);
    acciones.push(Accion::Anotar(origen(r)));
    Plan::Reparar {
        acciones,
        desenlace: Desenlace::Deshecha,
    }
}

fn completar(r: &Restauracion, colocar: bool) -> Plan {
    let hecha = Fase::Restaurando(Restauracion {
        paso: PasoRestauracion::Hecha,
        ..*r
    });
    let mut acciones = Vec::with_capacity(2);
    if colocar {
        acciones.push(Accion::Colocar);
    }
    acciones.push(Accion::Anotar(hecha));
    Plan::Reparar {
        acciones,
        desenlace: Desenlace::Completada,
    }
}

/// La decisión. Tabla (B = la base: no está / está / está y es la copia; T = el temporal: no
/// está / intacto / dañado; A = la base apartada está; L = algún lateral de la base en su sitio;
/// C = conflicto, un sitio de vuelta ocupado por otro fichero: devolver pisaría):
///
/// | Paso anotado | Estado | Plan |
/// |---|---|---|
/// | `hecha` | cualquiera | nada (falta volver al anterior: intercambio) |
/// | `copiar` | B está, sin A | deshacer: borrar el temporal, anotar el origen |
/// | `copiar` | B no está | informar (sin base) |
/// | `copiar` | B y A | informar (incoherente) |
/// | `apartar` | ni B ni A | informar (sin base) |
/// | `apartar` | B y A, o C | informar (incoherente) |
/// | `apartar` | B está sin A, o B no está con A; sin C | deshacer: devolver, borrar el temporal, anotar |
/// | `colocar` | sin A | informar (sin apartado) |
/// | `colocar` | B no está, sin L, T intacto | completar: colocar, anotar `hecha` |
/// | `colocar` | B no está, sin L, T no está o dañado, sin C | deshacer: devolver, borrar el temporal, anotar |
/// | `colocar` | B es la copia, T no está | completar: anotar `hecha` (con L o C también: los laterales son de la copia ya colocada) |
/// | `colocar` | lo demás | informar (incoherente) |
pub fn decidir(r: &Restauracion, obs: &Observacion) -> Plan {
    use PasoRestauracion::{Apartar, Colocar, Copiar, Hecha};
    // Devolver nunca pisa: con un sitio de vuelta ocupado no se deshace, se informa.
    let devolver = || {
        if obs.conflicto {
            Plan::Informar(Anomalia::Incoherente)
        } else {
            deshacer(r, true)
        }
    };
    match r.paso {
        Hecha => Plan::Nada,
        Copiar => match (obs.base, obs.apartada) {
            (Some(_), false) => deshacer(r, false),
            (None, _) => Plan::Informar(Anomalia::SinBase),
            (Some(_), true) => Plan::Informar(Anomalia::Incoherente),
        },
        Apartar => match (obs.base, obs.apartada) {
            (Some(_), false) | (None, true) => devolver(),
            (Some(_), true) => Plan::Informar(Anomalia::Incoherente),
            (None, false) => Plan::Informar(Anomalia::SinBase),
        },
        Colocar => match (obs.base, obs.temporal, obs.apartada, obs.laterales) {
            (_, _, false, _) => Plan::Informar(Anomalia::SinApartado),
            (None, Some(true), true, false) => completar(r, true),
            (None, None | Some(false), true, false) => devolver(),
            (Some(true), None, true, _) => completar(r, false),
            (None, _, true, true) | (Some(_), _, true, _) => Plan::Informar(Anomalia::Incoherente),
        },
    }
}
