//! Candidatos del `recall` (`Retrieval.recall`, `Retrieval.js:401-445`): los `k` vecinos de la
//! consulta en el espacio de trigger, con sus filas y los filtros duros aplicados en SQL.
//!
//! Los filtros son los de Node: sector y proyecto por clave de casado (`engram_match_key` en los
//! dos lados, porque el display es libre y «Cosmética» y «cosmetica» deben casar), topic por
//! igualdad exacta con el ARGUMENTO normalizado (el corpus ya está canónico, y comparar sin
//! función sobre la columna deja usar el índice), supersedidas ocultas salvo que se pidan y rango
//! de `created_at`. Node los concatenaba en el SQL; aquí es una sentencia fija con interruptores
//! (`?N = 0 OR ...`), que va a la caché de sentencias y es equivalente porque NULL no casa nunca.
//!
//! Puerta pública: [`candidatos`], [`filas_que_pasan`], [`Candidato`] y [`FiltrosRecall`].

use super::{comprobar_dimension, por_distancia};
use crate::almacen::estadisticas::{filtro, filtro_de_topic};
use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::{columnas_memoria, ids_json, Memoria};
use crate::almacen::nombres_proyecto::nombre_vigente;
use crate::almacen::sqlite::NumeroJs;
use crate::almacen::transaccion::Lectura;
use crate::almacen::Espacio;
use crate::error::ErrorAlmacen;
use std::collections::HashMap;

/// Filas de los candidatos con los filtros duros (`Retrieval.js:352-378` y la consulta de
/// `Retrieval.js:381-399`, sin el `JOIN` con la `vec0`: los vecinos ya salieron del índice).
/// Todas las columnas de la memoria (lista única, §3.5), no las 27 que seleccionaba Node: leer las
/// 11 de más cuesta menos que mantener otra lista de columnas que se desincronice.
/// `?2/?3` sector, `?4/?5` topic, `?6/?7` proyecto, `?8` incluir supersedidas, `?9/?10` desde y
/// `?11/?12` hasta; cada filtro lleva su interruptor porque un valor NULL (topic que se normaliza a
/// nada) debe seguir filtrando y no casar con ninguna fila.
const FILAS_DE_RECALL: &str = concat!(
    "SELECT ",
    columnas_memoria!(),
    " FROM memories m WHERE m.id IN (SELECT value FROM json_each(?1)) \
     AND (?2 = 0 OR engram_match_key(m.sector) = engram_match_key(?3)) \
     AND (?4 = 0 OR m.topic = ?5) \
     AND (?6 = 0 OR engram_match_key(m.project_scope) = engram_match_key(?7)) \
     AND (?8 = 1 OR m.superseded_by IS NULL) \
     AND (?9 = 0 OR m.created_at >= ?10) \
     AND (?11 = 0 OR m.created_at <= ?12)"
);

/// Filtros duros del `recall`. Un texto vacío equivale a no filtrar (`if (options.sector)` de
/// Node); un límite de fecha que no es un número finito tampoco filtra (`Number.isFinite`).
#[derive(Debug, Clone, Copy, Default)]
pub struct FiltrosRecall<'a> {
    /// Sector exacto.
    pub sector: Option<&'a str>,
    /// Se normaliza aquí (`normalizeTopic`): quien llama pasa el topic tal cual lo recibió.
    pub topic: Option<&'a str>,
    /// Ámbito de proyecto exacto.
    pub project_scope: Option<&'a str>,
    /// `include_superseded === true`.
    pub incluir_supersedidas: bool,
    /// `created_at >= creada_desde`, en milisegundos.
    pub creada_desde: Option<f64>,
    /// `created_at <= creada_hasta`, en milisegundos.
    pub creada_hasta: Option<f64>,
}

impl FiltrosRecall<'_> {
    /// ¿Hay algún filtro de USUARIO (`userFilterCount > 0` de `Retrieval.js:358-378`)? Texto no
    /// vacío en sector, topic o proyecto, o un límite de fecha finito. La cláusula de supersedidas
    /// no cuenta: va siempre y no debe por sí sola ampliar el pool. Un topic que se normaliza a
    /// nada SÍ cuenta (Node mira el argumento crudo).
    pub fn hay_filtro_de_usuario(&self) -> bool {
        [self.sector, self.topic, self.project_scope]
            .iter()
            .any(|t| t.is_some_and(|t| !t.is_empty()))
            || self.creada_desde.is_some_and(f64::is_finite)
            || self.creada_hasta.is_some_and(f64::is_finite)
    }
}

/// Un candidato: la fila completa de la memoria y su distancia coseno al `f32` exacto.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidato {
    /// Fila completa de la memoria.
    pub memoria: Memoria,
    /// El `f32` de sqlite-vec; `distance` en Node es este valor promovido a `double`.
    pub distancia: f32,
}

impl Candidato {
    /// `1 - distance`, calculada en `f64` como la de JavaScript (no en `f32`: difieren).
    pub fn similitud(&self) -> f64 {
        1.0 - f64::from(self.distancia)
    }
}

/// Interruptor numérico (`REAL` 0 o 1, como liga un `Number` de JavaScript) de un filtro opcional.
fn interruptor(activo: bool) -> NumeroJs {
    NumeroJs(if activo { 1.0 } else { 0.0 })
}

/// Las filas de `ids` que pasan los filtros duros, por id (las que no existen o no pasan, fuera).
/// Es el predicado de los filtros del recall aplicado a otras filas: las expansiones lo usan para
/// no colar vecinos fuera del recorte del usuario (`buildHardFilterPredicate` de
/// `ScoringPipeline.js`, que en Node repetía en JavaScript el casado de este SQL). Mismo SQL que
/// [`candidatos`], así que el criterio de casado tiene un solo dueño; quien no quiera excluir las
/// supersedidas pasa `incluir_supersedidas: true`.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn filas_que_pasan(
    l: &Lectura<'_>,
    ids: &[IdMemoria],
    f: &FiltrosRecall<'_>,
) -> Result<HashMap<IdMemoria, Memoria>, ErrorAlmacen> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(filas_filtradas(l, ids, f)?
        .into_iter()
        .map(|m| (m.id, m))
        .collect())
}

/// `FILAS_DE_RECALL` sobre `ids` con los filtros `f`.
fn filas_filtradas(
    l: &Lectura<'_>,
    ids: &[IdMemoria],
    f: &FiltrosRecall<'_>,
) -> Result<Vec<Memoria>, ErrorAlmacen> {
    let (fs, vs) = filtro(f.sector);
    let ambito = nombre_vigente(l, f.project_scope)?;
    let (fp, vp) = filtro(ambito.as_deref());
    let (ft, vt) = filtro_de_topic(f.topic);
    let desde = f.creada_desde.filter(|n| n.is_finite());
    let hasta = f.creada_hasta.filter(|n| n.is_finite());
    Ok(l.conexion().preparar(FILAS_DE_RECALL)?.filas(
        &[
            &ids_json(ids)?,
            &fs,
            &vs,
            &ft,
            &vt,
            &fp,
            &vp,
            &interruptor(f.incluir_supersedidas),
            &interruptor(desde.is_some()),
            &desde.map(NumeroJs),
            &interruptor(hasta.is_some()),
            &hasta.map(NumeroJs),
        ],
        Memoria::de_fila,
    )?)
}

/// Los candidatos del recall: los `k` vecinos más próximos de `consulta` en el espacio de trigger
/// y, de ellos, los que pasan los filtros, por orden de distancia (empates por id: DA-1).
///
/// `k` es el tamaño del pool que decide el recall del motor (`fetchLimit` de Node: `top_k`,
/// `max(3 × top_k, 50)` con filtros o sin supersedidas, el pool del reordenado...). Los filtros
/// caen DESPUÉS de los `k`, así que con muchas supersedidas o filtros estrechos pueden quedar
/// menos de `k` (F-9, reproducido a propósito mientras dure la paridad; DA-8 lo arregla después).
///
/// # Errors
///
/// [`ErrorAlmacen`] si la consulta no es un vector válido (dimensión, componentes finitos, norma no
/// nula) o falla la lectura en SQLite.
pub fn candidatos(
    l: &Lectura<'_>,
    consulta: &[f32],
    k: usize,
    f: &FiltrosRecall<'_>,
) -> Result<Vec<Candidato>, ErrorAlmacen> {
    comprobar_dimension(l, consulta, "recall: queryEmbedding")?;
    let vecinos = l.vecinos(Espacio::Trigger, consulta, k, None)?;
    if vecinos.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<IdMemoria> = vecinos.iter().map(|v| v.id).collect();
    let filas = filas_filtradas(l, &ids, f)?;
    Ok(
        por_distancia(&vecinos, filas.into_iter().map(|m| (m.id, m)).collect())
            .into_iter()
            .map(|(memoria, distancia)| Candidato { memoria, distancia })
            .collect(),
    )
}
