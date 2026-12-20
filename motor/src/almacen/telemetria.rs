//! Lecturas del almacén para el cruce del canario con el corpus (`bin/analyze-hook-log.js`,
//! `bin/autodepth-tune.js` y `bin/pulse.js`): la telemetría de uso de unas memorias por id y los
//! contadores del día. Solo lectura y sin efectos: jamás tocan `last_recalled_at` ni el ranking.
//!
//! Por qué un módulo aparte y no `estadisticas`: aquí la unidad es «estas memorias concretas que
//! citó el registro del canario», no el corpus entero, y las tres órdenes comparten la misma
//! lectura en lugar de repetir cada una su `SELECT … WHERE id IN (…)`.
//!
//! Puerta pública: [`TelemetriaMemoria`], [`por_ids`], [`NuevasDelDia`], [`nuevas_desde`].

use std::collections::HashMap;

use super::id::IdMemoria;
use super::modelo::{definir_fila, tipo_preferencia};
use super::sqlite::NumeroJs;
use super::transaccion::Lectura;
use crate::error::ErrorAlmacen;

/// Una memoria por id. Una sentencia fija y cacheada por id en vez de un `IN (?, ?, …)` dinámico:
/// SQLite limita las variables ligadas por sentencia y el registro puede citar miles de ids.
const POR_ID: &str = "SELECT id, trigger, topic, importance, volatility, recall_count, last_recalled_at, last_useful_at, created_at, superseded_by FROM memories WHERE id = ?1";

/// Memorias creadas desde un instante, sin las preferencias, y cuántas llevan ancla.
const NUEVAS: &str = concat!("SELECT COUNT(*), COALESCE(SUM(CASE WHEN anchor IS NOT NULL THEN 1 ELSE 0 END), 0) FROM memories WHERE created_at >= ?1 AND (type IS NULL OR type != '", tipo_preferencia!(), "')");

definir_fila! {
    /// Las columnas de uso de una memoria que cruza el canario.
    TelemetriaMemoria {
        id: i64 = "id",
        trigger: String = "trigger",
        topic: Option<String> = "topic",
        importance: Option<f64> = "importance",
        volatility: Option<f64> = "volatility",
        recall_count: Option<f64> = "recall_count",
        last_recalled_at: Option<i64> = "last_recalled_at",
        last_useful_at: Option<i64> = "last_useful_at",
        created_at: i64 = "created_at",
        superseded_by: Option<i64> = "superseded_by",
    }
}

/// Telemetría de las memorias de `ids` que EXISTEN (las supersedidas siguen existiendo; las
/// borradas no aparecen). Los ids no enteros no pueden existir y se saltan.
///
/// # Errors
/// El fallo de lectura del almacén.
pub fn por_ids(
    l: &Lectura<'_>,
    ids: &[f64],
) -> Result<HashMap<i64, TelemetriaMemoria>, ErrorAlmacen> {
    let mut filas = HashMap::new();
    for id in ids {
        // La regla «qué número de JSON puede ser un id» es de `IdMemoria` (auditoría 09/12,
        // M4-13): el `as i64` de antes saturaba un 1e300 a `i64::MAX` y devolvía la telemetría de
        // OTRA memoria si esa fila existía. Fuera de `[1, 2^63)` no hay fila posible: se salta.
        let Ok(id) = IdMemoria::desde_js(*id) else {
            continue;
        };
        let id = id.valor();
        if filas.contains_key(&id) {
            continue;
        }
        if let Some(fila) = l
            .conexion()
            .preparar(POR_ID)?
            .una(&[&NumeroJs::from(id)], TelemetriaMemoria::de_fila)?
        {
            filas.insert(id, fila);
        }
    }
    Ok(filas)
}

/// Memorias nuevas del día y cuántas llevan ancla.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NuevasDelDia {
    /// Memorias creadas desde el instante (sin preferencias).
    pub total: i64,
    /// De ellas, las ancladas.
    pub ancladas: i64,
}

/// Cuenta las memorias creadas desde `desde_ms` (las preferencias no son corpus).
///
/// # Errors
/// El fallo de lectura del almacén.
pub fn nuevas_desde(l: &Lectura<'_>, desde_ms: i64) -> Result<NuevasDelDia, ErrorAlmacen> {
    let fila = l
        .conexion()
        .preparar(NUEVAS)?
        .una(&[&NumeroJs::from(desde_ms)], |f| {
            Ok(NuevasDelDia {
                total: f.entero(0)?,
                ancladas: f.entero(1)?,
            })
        })?;
    Ok(fila.unwrap_or(NuevasDelDia {
        total: 0,
        ancladas: 0,
    }))
}
