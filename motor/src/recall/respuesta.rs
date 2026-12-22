//! Lo que devuelve el recall: las filas (ranking primario y anexos de las expansiones), el metadato
//! de la profundidad automática (la propiedad no enumerable `autoDepth` de Node) y los avisos de lo
//! que se degradó. Es el dato; el render a texto es de quien responde (herramienta, hook).
//!
//! Una fila también sabe presentarse a sus consumidores: al render ([`FilaRecall::a_spark`], lo que
//! leía `SparkFormatter` de un `match` de Node), al intercalado (`ConId`) y al reranker (trigger y
//! lesson). Así la herramienta `recall` y el hook comparten la misma traducción.
//!
//! Puerta pública: [`FilaRecall`], [`RespuestaRecall`] y [`AvisosRecall`].

use super::expansion::Puente;
use super::intercalado::es_resultado_primario;
use super::pata_negra::MetaProfundidad;
use super::piso_adaptativo::ConId;
use crate::almacen::ciclo::Cadena;
use crate::almacen::modelo::Memoria;
use crate::compat_js::iso_desde_ms;
use crate::formato::{CadenaDeSupersede, NodoDeCadena, Spark};
use crate::reranker::CandidatoRerank;
use std::fmt;
use std::num::NonZeroUsize;

/// Una fila de la respuesta. En las del ranking primario los campos de puntuación están todos (los
/// del canal apagado en `None`); en los anexos solo la similitud y el puente, como en Node.
#[derive(Debug, Clone, PartialEq)]
pub struct FilaRecall {
    /// La memoria, ya con la exposición de este recall reflejada si se refrescó.
    pub memoria: Memoria,
    /// `distance`: la del KNN en el primario; `1 - similitud` en un anexo con vector.
    pub distancia: Option<f64>,
    /// `similarity`: coseno del KNN, o la blanqueada con el blanqueo; en un anexo, el producto con
    /// su vector (`None` si no tiene).
    pub similitud: Option<f64>,
    /// `sim_lesson`, solo en modo dual.
    pub sim_leccion: Option<f64>,
    /// `recency_score`.
    pub recencia: Option<f64>,
    /// `rrf_score`.
    pub rrf: Option<f64>,
    /// `lex_rank`.
    pub rango_lexico: Option<NonZeroUsize>,
    /// `score`.
    pub puntuacion: Option<f64>,
    /// `topic_boosted`.
    pub reforzado: bool,
    /// `reached_by`: el canal del primario si alguna expansión actuó, o el de la expansión.
    pub alcance: Option<&'static str>,
    /// Puente de un anexo.
    pub puente: Option<Puente>,
    /// `in_primary_topk` de un anexo.
    pub en_top_k_primario: Option<bool>,
    /// `supersede_chain`, si la memoria participa en una cadena.
    pub cadena: Option<Cadena>,
}

impl FilaRecall {
    /// ¿Es del ranking PRIMARIO (`isPrimaryMatch`)? Los anexos de las expansiones no lo son.
    pub fn es_primaria(&self) -> bool {
        es_resultado_primario(self.alcance)
    }

    /// Lo que el render lee de la fila (el `match` de Node que recibe `SparkFormatter`).
    ///
    /// Los anexos van SIN `type` ni `due_at`: en Node su `SELECT` no lee esas columnas
    /// (`ScoringPipeline.js`, candidato a divergencia anotado en P4), así que una pendiente que
    /// llega por el grafo se pinta como un Spark normal. Se replica para que el texto sea el de
    /// Node.
    pub fn a_spark(&self) -> Spark {
        let m = &self.memoria;
        let anexo = self.puente.is_some();
        let (entidad_puente, similitud_puente) = match &self.puente {
            Some(Puente::Entidad { entidad, .. }) => (Some(entidad.clone()), None),
            Some(Puente::Semantico { similitud }) => (None, Some(*similitud)),
            None => (None, None),
        };
        Spark {
            id: Some(m.id),
            trigger: m.trigger.clone(),
            leccion: m.lesson.clone(),
            evidencia: m.evidence.clone(),
            topic: m.topic.clone(),
            ambito: m.project_scope.clone(),
            similitud: self.similitud,
            puntuacion: self.puntuacion,
            creado_en: m.created_at as f64,
            creado_en_iso: iso_desde_ms(m.created_at),
            ultimo_recall: m.last_recalled_at.map(|t| t as f64),
            ultimo_util: m.last_useful_at.map(|t| t as f64),
            volatilidad: m.volatility,
            alcanzado_por: self.alcance.map(str::to_string),
            entidad_puente,
            similitud_puente,
            tipo: m.tipo.clone().filter(|_| !anexo),
            vence_en: m.due_at.filter(|_| !anexo).map(|t| t as f64),
            // Los pone quien responde: están en otra tabla.
            condicion: None,
            esperando_a: None,
            supersede: self.cadena.as_ref().map(|c| CadenaDeSupersede {
                cadena: c
                    .eslabones
                    .iter()
                    .map(|e| NodoDeCadena {
                        id: e.id,
                        es_el_resultado: e.es_la_pedida,
                        es_cabeza: e.es_cabeza,
                    })
                    .collect(),
                trigger_de_cabeza: c.trigger_cabeza.clone(),
                esta_superado: c.supersedida,
                id_de_cabeza: Some(c.id_cabeza),
            }),
        }
    }
}

impl ConId for FilaRecall {
    fn id(&self) -> i64 {
        self.memoria.id.valor()
    }
}

impl CandidatoRerank for FilaRecall {
    fn trigger(&self) -> &str {
        &self.memoria.trigger
    }
    fn lesson(&self) -> &str {
        &self.memoria.lesson
    }
}

/// Degradaciones de la llamada (Node las tragaba en silencio): el recall sigue, pero queda contado.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AvisosRecall {
    /// La consulta léxica del RRF falló: el RRF siguió solo con el coseno.
    pub lexico_rrf_fallido: bool,
    /// La consulta léxica de la profundidad automática falló: siguió sin confirmación léxica.
    pub lexico_profundidad_fallido: bool,
    /// No se pudo leer el corpus del blanqueo: se puntuó con la similitud cruda.
    pub blanqueo_fallido: bool,
    /// El dial autorregulado de la profundidad no se pudo leer: se usó el del entorno.
    pub alfa_persistido_ilegible: bool,
    /// Anexos sin vector de trigger: van sin similitud.
    pub anexos_sin_vector: usize,
}

impl AvisosRecall {
    /// ¿Se degradó algo?
    pub fn alguno(&self) -> bool {
        self.lexico_rrf_fallido
            || self.lexico_profundidad_fallido
            || self.blanqueo_fallido
            || self.alfa_persistido_ilegible
            || self.anexos_sin_vector > 0
    }
}

/// El aviso en una línea, para que quien responde lo registre (el recall no escribe en ningún
/// registro: es una biblioteca). Vacío si no se degradó nada.
impl fmt::Display for AvisosRecall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let partes = [
            (
                self.lexico_rrf_fallido,
                "léxico del RRF fallido (solo coseno)",
            ),
            (
                self.lexico_profundidad_fallido,
                "léxico de la profundidad fallido (sin confirmación)",
            ),
            (self.blanqueo_fallido, "blanqueo fallido (similitud cruda)"),
            (
                self.alfa_persistido_ilegible,
                "dial de la profundidad ilegible (el del entorno)",
            ),
        ];
        let mut texto: Vec<String> = partes
            .iter()
            .filter(|(activo, _)| *activo)
            .map(|(_, t)| (*t).to_string())
            .collect();
        if self.anexos_sin_vector > 0 {
            texto.push(format!("{} anexos sin vector", self.anexos_sin_vector));
        }
        f.write_str(&texto.join("; "))
    }
}

/// Respuesta de una llamada.
#[derive(Debug, Clone, PartialEq)]
pub struct RespuestaRecall {
    /// Primario en su orden y, detrás, los anexos por entidad y los semánticos.
    pub filas: Vec<FilaRecall>,
    /// Telemetría de la profundidad automática, solo si era elegible.
    pub profundidad: Option<MetaProfundidad>,
    /// Lo que se degradó.
    pub avisos: AvisosRecall,
}
