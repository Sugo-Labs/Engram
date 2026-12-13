//! Topics distintos del corpus (`Retrieval.listDistinctTopics`, `Retrieval.js:666`): el índice
//! que el hook usa para detectar los topics activos de una consulta (boost de ranking) sin cargar
//! el corpus ni los vectores.
//!
//! No tiene sentencia propia: es `topics.topicCounts` (la distribución de topics, ya portada en
//! `estadisticas::contar_topics`) sin los recuentos y por orden alfabético. Las dos consultas de
//! Node filtran igual (topic no nulo ni vacío, supersedidas ocultas salvo que se pidan) y solo
//! difieren en agrupar y contar; mantener una segunda sentencia sería la misma consulta con otro
//! nombre.
//!
//! Orden: `ORDER BY topic` de SQLite compara los bytes UTF-8 (collation `BINARY`), igual que
//! `Ord` de `str`, así que el orden alfabético de Node y el de Rust coinciden también con topics
//! no ASCII.
//!
//! Puerta pública: [`topics_distintos`].

use crate::almacen::estadisticas::contar_topics;
use crate::almacen::transaccion::Lectura;
use crate::error::ErrorAlmacen;

/// Topics distintos no vacíos, por orden alfabético de bytes. Por defecto solo los de memorias
/// activas; con `incluir_supersedidas`, también los que solo aparecen en supersedidas.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn topics_distintos(
    l: &Lectura<'_>,
    incluir_supersedidas: bool,
) -> Result<Vec<String>, ErrorAlmacen> {
    let mut topics: Vec<String> = contar_topics(l, incluir_supersedidas)?
        .into_iter()
        .map(|r| r.clave)
        .collect();
    topics.sort_unstable();
    Ok(topics)
}
