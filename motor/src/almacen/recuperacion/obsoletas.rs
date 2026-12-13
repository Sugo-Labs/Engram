//! «Olfato» de obsolescencia (`Retrieval.findStaleSiblings`, `Retrieval.js:784-810`): dado un Spark
//! recién insertado, sus hermanos del MISMO topic que huelen a desfasados, los que probablemente
//! deja obsoletos y convendría superseder. Solo señaliza: el supersede lo firma una persona.
//!
//! Comparte con [`candidatos_similares`](super::candidatos_similares) el patrón «vecinos de
//! trigger y filtros después», pero con otra intención (proponer, no bloquear) y otros filtros
//! (topic, más viejos que el de referencia, volatilidad mínima y excluidos). Node lo deja como dos
//! funciones porque el ayudante común aún no paga su indirección (anti-cebolla); aquí lo común
//! ya es `por_distancia`.
//!
//! Gates anti-ruido, los de Node: mismo topic (sin topic no huele nada), solo los MÁS VIEJOS que la
//! referencia, volatilidad de al menos `volatilidad_minima` (las reglas atemporales envejecen bien
//! y no deben oler; una volatilidad NULL cuenta 0,3) y similitud de al menos `umbral`.
//!
//! Puerta pública: [`hermanas_obsoletas`], [`HermanaObsoleta`] y [`OpcionesObsoletas`].

use super::{comprobar_dimension, por_distancia};
use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::{definir_fila, ids_json};
use crate::almacen::sqlite::NumeroJs;
use crate::almacen::transaccion::Lectura;
use crate::almacen::Espacio;
use crate::compat_js::redondear_js;
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Valor as Json};

/// Filas de los vecinos (`Retrieval.js:795-810`). `?2` topic, `?3` `created_at` de la referencia,
/// `?4` volatilidad mínima y `?5` los ids excluidos (lista vacía: no excluye nada, equivale a no
/// añadir la cláusula como hace Node). Los tres números van como `REAL`, como los liga Node.
const FILAS: &str = "SELECT id, trigger, created_at, volatility, importance FROM memories WHERE id IN (SELECT value FROM json_each(?1)) AND superseded_by IS NULL AND topic = ?2 AND created_at < ?3 AND COALESCE(volatility, 0.3) >= ?4 AND id NOT IN (SELECT value FROM json_each(?5))";

/// Milisegundos por día (`86_400_000` de Node).
const MS_POR_DIA: f64 = 86_400_000.0;

definir_fila! {
    solo_lectura
    /// Fila de un vecino antes de calcular su similitud y su edad.
    FilaObsoleta {
        id: IdMemoria = "id",
        trigger: String = "trigger",
        created_at: i64 = "created_at",
        volatility: Option<f64> = "volatility",
        importance: Option<f64> = "importance",
    }
}

/// Parámetros de [`hermanas_obsoletas`]. Los umbrales los resuelve el llamador (en Node, el umbral
/// orgánico de contradicciones del backend si está activado y, si no, 0,85; `0,5` de volatilidad
/// mínima y `5` de máximo por defecto).
#[derive(Debug, Clone, Copy)]
pub struct OpcionesObsoletas<'a> {
    /// Topic del Spark de referencia: gate duro, vacío o ausente no huele nada.
    pub topic: Option<&'a str>,
    /// `created_at` (ms) del Spark de referencia: solo huelen los anteriores. Ausente: nada huele.
    pub creada_referencia: Option<f64>,
    /// Ids a excluir (el propio Spark y el supersedido en este mismo `remember`).
    pub excluir: &'a [IdMemoria],
    /// Similitud mínima trigger-trigger.
    pub umbral: f64,
    /// Volatilidad mínima para oler.
    pub volatilidad_minima: f64,
    /// Tope de resultados.
    pub maximo: usize,
}

/// Un hermano que huele a desfasado.
#[derive(Debug, Clone, PartialEq)]
pub struct HermanaObsoleta {
    /// Memoria hermana.
    pub id: IdMemoria,
    /// Su trigger completo.
    pub trigger: String,
    /// `1 - distancia`, en `f64`.
    pub similitud: f64,
    /// Volatilidad guardada; `None` si no tiene.
    pub volatilidad: Option<f64>,
    /// Importancia guardada; `None` si no tiene.
    pub importancia: Option<f64>,
    /// Instante de creación (ms epoch).
    pub created_at: i64,
    /// Días de diferencia con la referencia, redondeados como `Math.round`.
    pub edad_dias: f64,
}

impl HermanaObsoleta {
    /// La forma JSON de Node.
    pub fn a_json(&self) -> Json {
        let opcional = |v: Option<f64>| v.map_or(Json::Nulo, Json::Numero);
        objeto([
            ("id", self.id.a_json()),
            ("trigger", Json::Texto(self.trigger.clone())),
            ("similarity", Json::Numero(self.similitud)),
            ("volatility", opcional(self.volatilidad)),
            ("importance", opcional(self.importancia)),
            ("created_at", Json::Numero(self.created_at as f64)),
            ("age_days", Json::Numero(self.edad_dias)),
        ])
    }
}

/// Hermanos que huelen a desfasados respecto a un Spark de referencia, de más a menos parecidos.
/// Pide `max(4 × maximo, 20)` vecinos: tras filtrar topic, volatilidad, edad y excluidos caen
/// muchos del KNN bruto, más que en el dedup (los filtros van DESPUÉS de los `k`: F-9).
///
/// # Errors
///
/// [`ErrorAlmacen`] si la consulta no es un vector válido o falla la lectura en SQLite.
pub fn hermanas_obsoletas(
    l: &Lectura<'_>,
    consulta: &[f32],
    o: &OpcionesObsoletas<'_>,
) -> Result<Vec<HermanaObsoleta>, ErrorAlmacen> {
    comprobar_dimension(l, consulta, "findStaleSiblings: embedding")?;
    // Gate duro, DESPUÉS de comprobar la dimensión como Node.
    let (Some(topic), Some(referencia)) = (o.topic.filter(|t| !t.is_empty()), o.creada_referencia)
    else {
        return Ok(Vec::new());
    };
    let vecinos = l.vecinos(
        Espacio::Trigger,
        consulta,
        o.maximo.saturating_mul(4).max(20),
        None,
    )?;
    if vecinos.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<IdMemoria> = vecinos.iter().map(|v| v.id).collect();
    let filas = l.conexion().preparar(FILAS)?.filas(
        &[
            &ids_json(&ids)?,
            &topic,
            &NumeroJs(referencia),
            &NumeroJs(o.volatilidad_minima),
            &ids_json(o.excluir)?,
        ],
        FilaObsoleta::de_fila,
    )?;
    Ok(
        por_distancia(&vecinos, filas.into_iter().map(|f| (f.id, f)).collect())
            .into_iter()
            .map(|(f, distancia)| HermanaObsoleta {
                id: f.id,
                trigger: f.trigger,
                similitud: 1.0 - f64::from(distancia),
                volatilidad: f.volatility,
                importancia: f.importance,
                created_at: f.created_at,
                edad_dias: redondear_js((referencia - f.created_at as f64) / MS_POR_DIA),
            })
            .filter(|h| h.similitud >= o.umbral)
            .take(o.maximo)
            .collect(),
    )
}
