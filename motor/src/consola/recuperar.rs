//! Una llamada de recall con el vector YA calculado y las opciones con la forma del objeto
//! `options` de Node, para las órdenes que miden el recall (`evaluar`, `metamorficas`).
//!
//! Por qué el vector va aparte y las opciones como objeto: quien mide embebe cada consulta UNA vez
//! y la reutiliza en varias llamadas (los brazos del barrido, las variantes de una propiedad), y
//! construye las opciones con la misma forma que las herramientas y los hooks, de modo que el
//! banco entra por la misma puerta que el recall que sirve al usuario
//! ([`OpcionesRecall::desde_js`]) y no por una tubería paralela.
//!
//! Puerta pública: [`recuperar_con_opciones`].

use crate::almacen::Almacen;
use crate::json::Objeto;
use crate::recall::{recuperar, EntornoRecall, FilaRecall, OpcionesRecall, VectorFijo};

/// Recall de `consulta` con su `vector` y las `opciones` en forma de Node. Devuelve todas las filas
/// (primarias y anexos del grafo) en el orden del ranking.
///
/// # Errors
/// El mensaje del fallo del almacén o de una opción inválida.
pub fn recuperar_con_opciones(
    almacen: &mut Almacen,
    vector: &[f32],
    consulta: &str,
    opciones: &Objeto,
    entorno: &EntornoRecall,
    ahora: i64,
) -> Result<Vec<FilaRecall>, String> {
    recuperar(
        almacen,
        &VectorFijo(vector),
        consulta,
        &OpcionesRecall::desde_js(opciones),
        entorno,
        ahora,
    )
    .map(|r| r.filas)
    .map_err(|e| e.to_string())
}
