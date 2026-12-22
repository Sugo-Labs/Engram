//! SQL de la RECUPERACIÓN (`Retrieval.js`, `bridges.js` y las consultas léxicas del recall): lo que
//! el almacén aporta al `recall` del motor, a la captura (duplicados y hermanas obsoletas) y a los
//! puentes del grafo.
//!
//! Reparto por responsabilidad (un fichero cada una; aquí solo la puerta y lo común):
//! - [`candidatos`]: candidatos del `recall` (vecinos de trigger y filtros duros en SQL);
//! - `compartibles`: los vecinos que el nodo de la colmena puede ofrecer a otro (gate de `matchLocal`);
//! - `corpus`: los vectores del corpus activo que pide el blanqueo del `recall`;
//! - `duplicados`: `findSimilarCandidates`, los casi-duplicados al hacer `remember`;
//! - `obsoletas`: `findStaleSiblings`, los hermanos que huelen a desfasados;
//! - `propiedades`: las lecturas del banco de propiedades metamórficas (`engram metamorficas`);
//! - `lexico`: el rango BM25 de FTS5 que alimenta la fusión RRF y el auto-depth;
//! - `topics`: `listDistinctTopics`, el índice de topics del hook;
//! - [`puentes`]: `bridges.computeBridges`, la estructura del grafo entre los resultados.
//!
//! Aquí vive el SQL y su lectura, no el scoring: ponderar, reordenar, la fusión RRF, el dual, el
//! piso adaptativo, el tamaño del pool de vecinos y su tope de 4.096 son del `recall` del motor,
//! que pedirá los candidatos con estas funciones y nunca verá SQL. Tampoco hay función propia del
//! espacio de lesson del modo dual: es `Lectura::vecinos(Espacio::Lesson, ..)` sin ningún SQL (en
//! Node la consulta no unía con `memories` y contaba los huérfanos de F-1; en Rust no los hay: DA-3).
//! Lo que el recall refresca tras servir (exposición) ya está en `uso::refrescar_por_exposicion`,
//! la cadena de supersesión de cada resultado en `ciclo::cadena` y los vecinos de las expansiones
//! en `grafo`.
//!
//! Cómo se obtienen las similitudes (comprobado en el código de Node y no supuesto): los
//! candidatos del recall, los duplicados y las hermanas obsoletas usan `1 - distance` del KNN
//! (el `f32` de sqlite-vec convertido a `double`); NINGUNA pasa por `vec_to_json`. Por eso aquí no
//! hay emulación de DA-2: coinciden con Node al bit. La única lectura de un vector por texto en la
//! recuperación son las expansiones por entidad y semántica y el blanqueo, que son scoring del
//! motor (usan `Lectura::vector`, y ahí sí es DA-2).
//!
//! Qué reproduce a propósito de Node (paridad, decisión 7 del dueño): los vecinos se piden con el
//! mismo `k` y los filtros van DESPUÉS, sobre esas filas (F-9 y F-10). Filtrar antes y sin topes es
//! DA-8, que llega después de la paridad.
//!
//! Puerta pública: todo lo que reexportan los submódulos.

mod candidatos;
mod compartibles;
mod corpus;
mod duplicados;
mod lexico;
mod obsoletas;
mod propiedades;
mod puentes;
mod topics;

#[cfg(test)]
mod pruebas;

pub use candidatos::{candidatos, filas_que_pasan, Candidato, FiltrosRecall};
pub(in crate::almacen) use compartibles::{sql_compartible, sql_visible};
pub use compartibles::{vecinos_compartibles, FilaCompartible};
pub use corpus::vectores_de_activas;
pub use duplicados::{candidatos_similares, candidatos_similares_entre, CandidatoSimilar};
pub use lexico::rango_lexico;
pub use obsoletas::{hermanas_obsoletas, HermanaObsoleta, OpcionesObsoletas};
pub use propiedades::{hijas_directas, muestra_para_duplicados, supersedidas, MuestraDuplicado};
pub use puentes::{puentes, OpcionesPuentes, ParPuente, PuenteSaliente, Puentes, TipoPuente};
pub use topics::topics_distintos;

use std::collections::HashMap;

use super::id::IdMemoria;
use super::transaccion::Lectura;
use super::vectores::Vecino;
use crate::error::ErrorAlmacen;

/// Comprueba la dimensión de la consulta con el mensaje propio de cada función de Node
/// (`recall: queryEmbedding debe tener N dimensiones`...). Va ANTES de buscar para que una consulta
/// mal formada dé el mismo error que Node y no el genérico de «vector rechazado».
fn comprobar_dimension(l: &Lectura<'_>, consulta: &[f32], quien: &str) -> Result<(), ErrorAlmacen> {
    if consulta.len() == l.dimension() {
        Ok(())
    } else {
        Err(ErrorAlmacen::regla(format!(
            "{quien} debe tener {} dimensiones",
            l.dimension()
        )))
    }
}

/// Une los vecinos (que ya vienen en orden `(distancia, id)`) con las filas que los filtros de SQL
/// dejaron pasar, que salen en el orden que SQLite quiera. Conserva el orden de distancia y la
/// distancia exacta de cada vecino; el vecino cuya fila no pasó el filtro se descarta. Es lo que en
/// Node hacía el `JOIN` con `ORDER BY v.distance`, con el desempate por id de DA-1.
fn por_distancia<T>(vecinos: &[Vecino], filas: Vec<(IdMemoria, T)>) -> Vec<(T, f32)> {
    let mut por_id: HashMap<IdMemoria, T> = filas.into_iter().collect();
    vecinos
        .iter()
        .filter_map(|v| por_id.remove(&v.id).map(|fila| (fila, v.distancia)))
        .collect()
}
