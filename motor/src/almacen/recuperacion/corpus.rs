//! Los vectores de trigger del corpus ACTIVO, que el blanqueo del recall necesita para calcular su
//! transformación (`loadCorpusEmbeddings` de `src/whiten.js`). Las supersedidas no entran: no deben
//! sesgar la media ni las componentes.
//!
//! El orden es el de id, el mismo en que Node recorre `memories_vec`: las sumas de la media y de la
//! iteración de potencia van en ese orden y fijan los bits. Las memorias son las vivas, de las que
//! es dueño [`crate::almacen::vivas::Vivas`] (una sola definición para el grafo y para esto). El
//! vector es el `f32` exacto (Node relee el texto de `vec_to_json`: DA-2).
//!
//! Puerta pública: [`vectores_de_activas`].

use crate::almacen::id::IdMemoria;
use crate::almacen::transaccion::Lectura;
use crate::almacen::vivas::Vivas;
use crate::almacen::Espacio;
use crate::error::ErrorAlmacen;

/// Id y vector de trigger de cada memoria activa con vector, por id.
///
/// # Errors
///
/// El error de SQLite al leer los ids.
pub fn vectores_de_activas(l: &Lectura<'_>) -> Result<Vec<(IdMemoria, Vec<f32>)>, ErrorAlmacen> {
    Ok(Vivas::de(l)?
        .ids()
        .iter()
        .filter_map(|id| l.vector(Espacio::Trigger, *id).map(|v| (*id, v)))
        .collect())
}
