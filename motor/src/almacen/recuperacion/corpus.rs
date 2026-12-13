//! Los vectores de trigger del corpus ACTIVO, que el blanqueo del recall necesita para calcular su
//! transformación (`loadCorpusEmbeddings` de `src/whiten.js`). Las supersedidas no entran: no deben
//! sesgar la media ni las componentes.
//!
//! El orden es el de id, el mismo en que Node recorre `memories_vec`: las sumas de la media y de la
//! iteración de potencia van en ese orden y fijan los bits. La consulta de los nodos es la del grafo
//! semántico (activas con vector), una sola para los dos usos. El vector es el `f32` exacto (Node
//! relee el texto de `vec_to_json`: DA-2).
//!
//! Puerta pública: [`vectores_de_activas`].

use crate::almacen::grafo::NODOS_DE_ARISTAS;
use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::CampoFila;
use crate::almacen::transaccion::Lectura;
use crate::almacen::Espacio;
use crate::error::ErrorAlmacen;

/// Id y vector de trigger de cada memoria activa con vector, por id.
///
/// # Errors
///
/// El error de SQLite al leer los ids.
pub fn vectores_de_activas(l: &Lectura<'_>) -> Result<Vec<(IdMemoria, Vec<f32>)>, ErrorAlmacen> {
    let ids = l
        .conexion()
        .preparar(NODOS_DE_ARISTAS)?
        .filas(&[], |f| IdMemoria::leer(f, 0))?;
    Ok(ids
        .into_iter()
        .filter_map(|id| l.vector(Espacio::Trigger, id).map(|v| (id, v)))
        .collect())
}
