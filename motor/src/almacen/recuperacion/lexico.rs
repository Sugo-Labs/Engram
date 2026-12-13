//! Canal léxico del recall: el orden BM25 de FTS5 sobre el TEXTO de la consulta
//! (`Retrieval.js:482-495`, y el auto-depth de `ScoringPipeline.js:114-121`, que ejecuta la misma
//! sentencia). Alimenta la fusión RRF (coseno + léxico por rango) y la doble confirmación del
//! auto-depth.
//!
//! La consulta se arma como `"t1" OR "t2" ...` con los tokens de `vocabulario::tokenizar` (los de
//! `topic-boost.js`): solo `a-z0-9`, así que no hay forma de inyectar sintaxis de FTS5 y las
//! comillas se pueden poner sin escapar (Node hace un `replace` de comillas que nunca encuentra
//! nada). Sin tokens no se consulta: `MATCH ''` es un error de sintaxis de FTS5.
//!
//! Node traga cualquier error de este MATCH (`try/catch`) y degrada a «solo coseno». Aquí el
//! error sube tal cual: la decisión de degradar es del recall del motor, no del almacén.
//!
//! Puerta pública: [`rango_lexico`].

use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::CampoFila;
use crate::almacen::sqlite::NumeroJs;
use crate::almacen::transaccion::Lectura;
use crate::error::ErrorAlmacen;
use crate::vocabulario::tokenizar;
use crate::vocabulario::topic_boost::LONGITUD_MINIMA_TOKEN;

/// `Retrieval.js:486`: los `rowid` por relevancia BM25 (`rank`, el mejor primero). El `LIMIT` va
/// como `REAL`, como liga Node un `Number`.
const RANGO_BM25: &str =
    "SELECT rowid FROM memories_fts WHERE memories_fts MATCH ?1 ORDER BY rank LIMIT ?2";

/// Ids de memoria en orden de relevancia léxica para `texto`, como mucho `limite` (el `fetchLimit`
/// del recall). Sin tokens significativos, vacío. La posición (1-based) de cada id es su rango BM25.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn rango_lexico(
    l: &Lectura<'_>,
    texto: &str,
    limite: usize,
) -> Result<Vec<IdMemoria>, ErrorAlmacen> {
    let terminos: Vec<String> = tokenizar(texto, LONGITUD_MINIMA_TOKEN)
        .iter()
        .map(|t| format!("\"{t}\""))
        .collect();
    if terminos.is_empty() {
        return Ok(Vec::new());
    }
    Ok(l.conexion()
        .preparar(RANGO_BM25)?
        .filas(&[&terminos.join(" OR "), &NumeroJs(limite as f64)], |f| {
            IdMemoria::leer(f, 0)
        })?)
}
