//! Casi-duplicados de una memoria candidata (`Retrieval.findSimilarCandidates`,
//! `Retrieval.js:703-724`): las memorias ACTIVAS cuyo trigger se parece lo bastante al que se va a
//! guardar, para avisar antes de insertar un duplicado encubierto.
//!
//! Diferencias con el `recall`, que son las de Node: SIEMPRE oculta las supersedidas, NO admite
//! filtros de sector ni topic (el chequeo debe ser global), devuelve una carga mínima y puede
//! excluir un id (el `remember` con `supersedes: X` no debe avisar de que X se parece a sí misma).
//! Pide `3 × top_k` vecinos porque tras ocultar supersedidas y quitar el excluido caen algunos
//! (los filtros van DESPUÉS de los `k`, paridad con Node: F-9).
//!
//! La similitud es `1 - distancia` del KNN, sin pasar por `vec_to_json` (no hay DA-2 aquí).
//!
//! Puerta pública: [`candidatos_similares`] y [`CandidatoSimilar`].

use super::{comprobar_dimension, por_distancia};
use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::{definir_fila, ids_json};
use crate::almacen::sqlite::NumeroJs;
use crate::almacen::transaccion::Lectura;
use crate::almacen::Espacio;
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Valor as Json};
use std::collections::HashSet;

/// Filas de los vecinos (`Retrieval.js:707-715`): activas y, si se pide, distintas del excluido.
/// `?2` es el interruptor del excluido y `?3` su id (`m.id != ?` de Node, con el `Number` como
/// `REAL`).
const FILAS: &str = "SELECT id, trigger, topic, created_at FROM memories WHERE id IN (SELECT value FROM json_each(?1)) AND superseded_by IS NULL AND (?2 = 0 OR id != ?3)";

definir_fila! {
    solo_lectura
    /// Fila de un vecino antes de calcular su similitud.
    FilaDuplicado {
        id: IdMemoria = "id",
        trigger: String = "trigger",
        topic: Option<String> = "topic",
        created_at: i64 = "created_at",
    }
}

/// Un casi-duplicado.
#[derive(Debug, Clone, PartialEq)]
pub struct CandidatoSimilar {
    /// Memoria parecida.
    pub id: IdMemoria,
    /// Su trigger completo.
    pub trigger: String,
    /// Su topic.
    pub topic: Option<String>,
    /// Instante de creación (ms epoch).
    pub created_at: i64,
    /// `1 - distancia`, en `f64`.
    pub similitud: f64,
}

impl CandidatoSimilar {
    /// ¿Merece el aviso de casi-duplicado? Dos escalones de `indexMemory`: la similitud alcanza el
    /// umbral general, o alcanza el más bajo del MISMO topic (los casi-duplicados que el coseno
    /// confunde suelen vivir dentro de un topic). Un solo dueño para la captura (`remember`) y para
    /// la prueba de duplicados del banco metamórfico: si cambia una regla, cambia la otra.
    pub fn es_casi_duplicada(
        &self,
        umbral: f64,
        umbral_mismo_topic: f64,
        topic: Option<&str>,
    ) -> bool {
        self.similitud >= umbral
            || (self.similitud >= umbral_mismo_topic
                && topic.is_some_and(|t| !t.is_empty())
                && self.topic.as_deref() == topic)
    }

    /// La forma JSON de Node: `{id, trigger, topic, created_at, similarity}`.
    pub fn a_json(&self) -> Json {
        objeto([
            ("id", self.id.a_json()),
            ("trigger", Json::Texto(self.trigger.clone())),
            ("topic", self.topic.clone().map_or(Json::Nulo, Json::Texto)),
            ("created_at", Json::Numero(self.created_at as f64)),
            ("similarity", Json::Numero(self.similitud)),
        ])
    }
}

/// Memorias activas con similitud de coseno trigger-trigger de al menos `umbral` con `consulta`,
/// de más a menos parecida y como mucho `top_k`. `excluir` descarta una memoria concreta.
///
/// El umbral lo resuelve el llamador (en Node, `options.threshold` y, sin él, el umbral orgánico
/// de duplicados del backend activo si está activado y, si no, 0,92): es política de captura.
///
/// # Errors
///
/// [`ErrorAlmacen`] si la consulta no es un vector válido o falla la lectura en SQLite.
pub fn candidatos_similares(
    l: &Lectura<'_>,
    consulta: &[f32],
    top_k: usize,
    excluir: Option<IdMemoria>,
    umbral: f64,
) -> Result<Vec<CandidatoSimilar>, ErrorAlmacen> {
    buscar(l, consulta, top_k, excluir, None, umbral)
}

/// [`candidatos_similares`] solo entre las memorias `admitidas`: para quien compara dentro de un
/// grupo (los pendientes de un proyecto) sin que los vecinos de fuera le ocupen los huecos.
///
/// # Errors
///
/// Los de [`candidatos_similares`].
pub fn candidatos_similares_entre(
    l: &Lectura<'_>,
    consulta: &[f32],
    top_k: usize,
    admitidas: &HashSet<IdMemoria>,
    umbral: f64,
) -> Result<Vec<CandidatoSimilar>, ErrorAlmacen> {
    buscar(l, consulta, top_k, None, Some(admitidas), umbral)
}

fn buscar(
    l: &Lectura<'_>,
    consulta: &[f32],
    top_k: usize,
    excluir: Option<IdMemoria>,
    admitidas: Option<&HashSet<IdMemoria>>,
    umbral: f64,
) -> Result<Vec<CandidatoSimilar>, ErrorAlmacen> {
    comprobar_dimension(l, consulta, "findSimilarCandidates: queryEmbedding")?;
    let k = top_k.saturating_mul(3);
    let vecinos = l.vecinos(Espacio::Trigger, consulta, k, admitidas)?;
    if vecinos.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<IdMemoria> = vecinos.iter().map(|v| v.id).collect();
    let filas = l.conexion().preparar(FILAS)?.filas(
        &[
            &ids_json(&ids)?,
            &NumeroJs(if excluir.is_some() { 1.0 } else { 0.0 }),
            &excluir.map(NumeroJs::from),
        ],
        FilaDuplicado::de_fila,
    )?;
    Ok(
        por_distancia(&vecinos, filas.into_iter().map(|f| (f.id, f)).collect())
            .into_iter()
            .map(|(f, distancia)| CandidatoSimilar {
                id: f.id,
                trigger: f.trigger,
                topic: f.topic,
                created_at: f.created_at,
                similitud: 1.0 - f64::from(distancia),
            })
            .filter(|c| c.similitud >= umbral)
            .take(top_k)
            .collect(),
    )
}
