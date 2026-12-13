//! Cosecha del corpus: Sparks que son MEMORIA MAL GUARDADA (porte de `src/pending-harvest.js`).
//!
//! El corpus acumula destellos-handoff («retomar X») y Sparks de estado («pendiente de publicar Y»)
//! que en realidad son memoria prospectiva o de trabajo. Este módulo los DETECTA (heurística
//! cero-LLM, solo texto) y CLASIFICA cada uno en un destino ([`Propuesta`]); la FIRMA es del dueño
//! ([`aplicar`]): el motor propone, el humano decide, y borrar es irreversible, así que se prefiere
//! proponer de menos.
//!
//! Reparto (un dueño por regla):
//! - `perfil`: qué casa el perfil y a qué destino va cada fila (puro, sin base de datos).
//! - `deteccion`: lectura del corpus, descartes persistidos, guarda del slot único del handoff y
//!   correcciones manuales del dueño.
//! - `aplicacion`: la firma atómica (insertar la pendiente o el handoff y borrar el Spark viejo).
//!
//! Puerta pública: [`detectar`], [`aplicar`], [`descartar`], [`descartados`], [`Candidato`],
//! [`Propuesta`], [`Correccion`], [`Resultado`] y los tipos de propuesta.

mod aplicacion;
mod deteccion;
mod perfil;

pub use aplicacion::{aplicar, Resultado};
pub use deteccion::{descartados, descartar, detectar, Correccion};

use crate::almacen::id::IdMemoria;
use crate::almacen::transaccion::Lectura;
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Objeto, Valor as Json};
use std::collections::HashMap;

/// Por qué se retira un candidato en vez de convertirlo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotivoRetiro {
    /// Perfil handoff-estado con edad igual o mayor que el plazo del handoff.
    Rancio,
    /// Otro candidato más reciente del mismo proyecto ocupa el slot único.
    Slot,
    /// El proyecto ya tiene un handoff vivo más reciente.
    ViveMasFresco,
}

impl MotivoRetiro {
    /// La etiqueta de Node (`reason`).
    pub fn etiqueta(self) -> &'static str {
        match self {
            MotivoRetiro::Rancio => "rancio",
            MotivoRetiro::Slot => "slot",
            MotivoRetiro::ViveMasFresco => "live-fresher",
        }
    }
}

/// Conversión propuesta a pendiente (`type = 'prospective'`).
#[derive(Debug, Clone, PartialEq)]
pub struct PropuestaPendiente {
    /// Señal heredada de la propuesta anterior si el dueño la forzó.
    pub senal: Option<String>,
    /// Forzada por el dueño (`--como-pendiente`).
    pub forzada: bool,
    /// Acción imperativa destilada del trigger.
    pub accion: String,
    /// `time` si el texto menciona una fecha u hora; `event` si no. Al aplicar siempre es `event`.
    pub cue: &'static str,
    /// Proyecto heredado del Spark.
    pub ambito: Option<String>,
    /// La mención de fecha u hora, si la hay.
    pub pista_fecha: Option<String>,
    /// La lesson pasa de 500 y se recortará con elipsis al aplicar.
    pub leccion_recortada: bool,
}

/// Conversión propuesta a handoff (capa efímera).
#[derive(Debug, Clone, PartialEq)]
pub struct PropuestaHandoff {
    /// Señal del perfil que disparó (o heredada si el dueño lo forzó).
    pub senal: Option<String>,
    /// Forzada por el dueño (`--como-handoff`).
    pub forzada: bool,
    /// Edad del contenido en ms.
    pub edad_ms: f64,
    /// Resumen: la acción destilada.
    pub resumen: String,
    /// Detalle: la lesson recortada al tope del handoff.
    pub detalle: String,
    /// El detalle se recortó.
    pub detalle_recortado: bool,
    /// Proyecto heredado del Spark.
    pub ambito: Option<String>,
}

/// Retirada sin insertar nada.
#[derive(Debug, Clone, PartialEq)]
pub struct PropuestaRetiro {
    /// Por qué se retira.
    pub motivo: MotivoRetiro,
    /// Señal del perfil handoff-estado que casó.
    pub senal: Option<String>,
    /// Edad del contenido en ms.
    pub edad_ms: f64,
    /// Proyecto del Spark.
    pub ambito: Option<String>,
}

/// El destino propuesto de un candidato.
#[derive(Debug, Clone, PartialEq)]
pub enum Propuesta {
    /// A pendiente.
    Pendiente(PropuestaPendiente),
    /// A handoff.
    Handoff(PropuestaHandoff),
    /// Retirar.
    Retirar(PropuestaRetiro),
}

fn texto_o_nulo(t: &Option<String>) -> Json {
    t.as_ref().map_or(Json::Nulo, |s| Json::Texto(s.clone()))
}

impl Propuesta {
    /// La forma JSON de Node (`proposal`), con las claves en su orden.
    pub fn a_json(&self) -> Json {
        let mut o = Objeto::new();
        match self {
            Propuesta::Pendiente(p) => {
                o.insertar("kind", Json::Texto("pending".to_owned()));
                o.insertar("signal", texto_o_nulo(&p.senal));
                if p.forzada {
                    o.insertar("forced", Json::Booleano(true));
                }
                o.insertar("action", Json::Texto(p.accion.clone()));
                o.insertar("cueKind", Json::Texto(p.cue.to_owned()));
                o.insertar("projectScope", texto_o_nulo(&p.ambito));
                o.insertar("dateHint", texto_o_nulo(&p.pista_fecha));
                o.insertar("lessonTruncated", Json::Booleano(p.leccion_recortada));
            }
            Propuesta::Handoff(p) => {
                o.insertar("kind", Json::Texto("handoff".to_owned()));
                o.insertar("signal", texto_o_nulo(&p.senal));
                if p.forzada {
                    o.insertar("forced", Json::Booleano(true));
                }
                o.insertar("ageMs", Json::Numero(p.edad_ms));
                o.insertar("resumen", Json::Texto(p.resumen.clone()));
                o.insertar("detalle", Json::Texto(p.detalle.clone()));
                o.insertar("detalleTruncated", Json::Booleano(p.detalle_recortado));
                o.insertar("projectScope", texto_o_nulo(&p.ambito));
            }
            Propuesta::Retirar(p) => {
                o.insertar("kind", Json::Texto("retire".to_owned()));
                o.insertar("reason", Json::Texto(p.motivo.etiqueta().to_owned()));
                o.insertar("signal", texto_o_nulo(&p.senal));
                o.insertar("ageMs", Json::Numero(p.edad_ms));
                o.insertar("projectScope", texto_o_nulo(&p.ambito));
            }
        }
        Json::Objeto(o)
    }
}

/// Un Spark candidato con su ficha, su cadena de supersede y su propuesta.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidato {
    /// Id del Spark.
    pub id: IdMemoria,
    /// Trigger.
    pub trigger: String,
    /// Lesson.
    pub lesson: String,
    /// Topic, si tiene.
    pub topic: Option<String>,
    /// Proyecto, si tiene.
    pub ambito: Option<String>,
    /// Alta, en ms.
    pub creada: i64,
    /// Predecesores transitivos (los que este Spark sustituyó), los más profundos primero: el
    /// orden seguro de borrado. El candidato es cabeza de un ÁRBOL de supersede, no solo de una
    /// cadena (la relación es N a 1).
    pub cadena: Vec<IdMemoria>,
    /// A dónde propone ir.
    pub propuesta: Propuesta,
}

impl Candidato {
    /// La forma JSON de Node: la ficha, `chainIds` y `proposal`.
    pub fn a_json(&self) -> Json {
        let ids = self.cadena.iter().map(|i| i.a_json()).collect();
        objeto([
            ("id", self.id.a_json()),
            ("trigger", Json::Texto(self.trigger.clone())),
            ("lesson", Json::Texto(self.lesson.clone())),
            ("topic", texto_o_nulo(&self.topic)),
            ("project_scope", texto_o_nulo(&self.ambito)),
            ("created_at", Json::Numero(self.creada as f64)),
            ("chainIds", Json::Lista(ids)),
            ("proposal", self.propuesta.a_json()),
        ])
    }
}

/// Desglose de candidatos por destino propuesto (`summarizeHarvest`): lo que el aviso de arranque
/// cuenta al usuario.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResumenCosecha {
    /// Candidatos en total.
    pub total: usize,
    /// Los que irían a pendiente.
    pub pendiente: usize,
    /// Los que irían a handoff.
    pub handoff: usize,
    /// Los que se retirarían (rancios).
    pub retiro: usize,
}

/// Cuenta los candidatos por destino en UNA pasada de detección, sin correcciones del dueño
/// (`summarizeHarvest(db)`: el aviso de arranque no las aplica) y sin embeber nada.
///
/// # Errors
/// El del almacén.
pub fn resumir(l: &Lectura<'_>, ahora: i64, ttl_ms: f64) -> Result<ResumenCosecha, ErrorAlmacen> {
    let mut r = ResumenCosecha::default();
    for c in detectar(l, ahora, ttl_ms, &HashMap::new())? {
        r.total += 1;
        match c.propuesta {
            Propuesta::Pendiente(_) => r.pendiente += 1,
            Propuesta::Handoff(_) => r.handoff += 1,
            Propuesta::Retirar(_) => r.retiro += 1,
        }
    }
    Ok(r)
}
