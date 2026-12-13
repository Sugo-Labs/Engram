//! Lectura de argumentos y escritura de resultados común a las operaciones de dominio del
//! arnés: una sola forma de decir «campo opcional», «entero obligatorio» o «vector del guion».
//!
//! Semántica de los argumentos: el guion es JSON; un campo ausente y un `null` explícito son
//! cosas distintas solo donde Node las distingue (los campos editables de `cambio`); en el
//! resto, ausente y `null` valen lo mismo, como `x ?? null` de las operaciones de Node.

use super::{vector_de_arg, ErrorOperacion};
use crate::almacen::IdMemoria;
use crate::compat_js::es_entero_js;
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Valor as Json};

/// Clase del error que el catálogo reconoce para DA-5 (vector rechazado al escribir).
pub(super) use super::super::catalogo::TIPO_VECTOR_INVALIDO;

impl From<ErrorAlmacen> for ErrorOperacion {
    /// El texto del error es su `Display` (el de Node para las reglas de dominio); un vector
    /// rechazado lleva además su clase para que el comparador pueda ampararlo en DA-5.
    fn from(e: ErrorAlmacen) -> ErrorOperacion {
        let tipo = matches!(e, ErrorAlmacen::Vector { .. }).then_some(TIPO_VECTOR_INVALIDO);
        ErrorOperacion {
            mensaje: e.to_string(),
            tipo,
        }
    }
}

/// Entero obligatorio del argumento `campo`.
pub(super) fn entero(args: &Json, campo: &str) -> Result<i64, ErrorOperacion> {
    entero_opcional(args, campo)?
        .ok_or_else(|| ErrorOperacion::con_mensaje(format!("falta el argumento «{campo}»")))
}

/// Id de memoria obligatorio del argumento `campo`. Un valor que no sea id (0, negativo, decimal)
/// es un fallo del guion: las operaciones que reciben ids tipados no pueden expresarlo, y los casos
/// de ids inválidos del catálogo van por las operaciones que aún reciben el `f64` de JSON.
pub(super) fn id_memoria(args: &Json, campo: &str) -> Result<IdMemoria, ErrorOperacion> {
    let n = entero(args, campo)?;
    IdMemoria::nuevo(n)
        .map_err(|_| ErrorOperacion::con_mensaje(format!("«{campo}» no es un id de memoria")))
}

/// Entero opcional (`null` o ausente: `None`).
pub(super) fn entero_opcional(args: &Json, campo: &str) -> Result<Option<i64>, ErrorOperacion> {
    match args.campo(campo) {
        None | Some(Json::Nulo) => Ok(None),
        Some(v) => v
            .como_numero()
            .map(|n| Some(n as i64))
            .ok_or_else(|| ErrorOperacion::con_mensaje(format!("«{campo}» no es un número"))),
    }
}

/// Número opcional como `f64`.
pub(super) fn numero_opcional(args: &Json, campo: &str) -> Result<Option<f64>, ErrorOperacion> {
    match args.campo(campo) {
        None | Some(Json::Nulo) => Ok(None),
        Some(v) => v
            .como_numero()
            .map(Some)
            .ok_or_else(|| ErrorOperacion::con_mensaje(format!("«{campo}» no es un número"))),
    }
}

/// Texto opcional (`null` o ausente: `None`).
pub(super) fn texto_opcional<'a>(
    args: &'a Json,
    campo: &str,
) -> Result<Option<&'a str>, ErrorOperacion> {
    match args.campo(campo) {
        None | Some(Json::Nulo) => Ok(None),
        Some(v) => v
            .como_texto()
            .map(Some)
            .ok_or_else(|| ErrorOperacion::con_mensaje(format!("«{campo}» no es un texto"))),
    }
}

/// Texto obligatorio; ausente equivale a vacío (así lo trata `!trigger` en Node: el almacén
/// responde con su propio mensaje de campo obligatorio).
pub(super) fn texto_o_vacio<'a>(args: &'a Json, campo: &str) -> Result<&'a str, ErrorOperacion> {
    Ok(texto_opcional(args, campo)?.unwrap_or(""))
}

/// Vector `{"vs": [semilla, dim]}` opcional.
pub(super) fn vector_opcional(
    args: &Json,
    campo: &str,
) -> Result<Option<Vec<f32>>, ErrorOperacion> {
    match args.campo(campo) {
        None | Some(Json::Nulo) => Ok(None),
        Some(v) => vector_de_arg(v).map(Some),
    }
}

/// `{"id": n, "created": b}`, la forma de `upsertPreference`, `insertPendingSync` y
/// `upsertHandoff`.
pub(super) fn id_y_creada(id: IdMemoria, creada: bool) -> Json {
    objeto([("id", id.a_json()), ("created", Json::Booleano(creada))])
}

/// Un entero como JSON.
pub(super) fn num(n: i64) -> Json {
    Json::Numero(n as f64)
}

/// `true` solo si el campo es EXACTAMENTE el booleano `true` (`x === true` de Node: ausente, `null`
/// y cualquier otro valor son `false`).
pub(super) fn es_verdadero(args: &Json, campo: &str) -> bool {
    args.campo(campo).and_then(Json::como_booleano) == Some(true)
}

/// El número del campo, o `NaN` si falta o no es un número. `NaN` es como el almacén recibe «no es
/// un número» en las validaciones que Node hace con `typeof x === 'number'` o `Number.isInteger`.
pub(super) fn numero_o_nan(args: &Json, campo: &str) -> f64 {
    args.campo(campo)
        .and_then(Json::como_numero)
        .unwrap_or(f64::NAN)
}

/// `Number.isInteger(x)`: el valor solo cuenta si es un número sin parte fraccionaria. `null`,
/// ausente, texto o un decimal dan `None` (Node los trata como «no es entero» y cae al valor por
/// defecto).
pub(super) fn entero_js(args: &Json, campo: &str) -> Option<i64> {
    args.campo(campo)
        .and_then(Json::como_numero)
        .filter(|n| es_entero_js(*n))
        .map(|n| n as i64)
}

/// Como [`entero_js`] pero para un id de memoria.
///
/// Node acepta cualquier entero (también 0 y negativos; paridad, pendiente de decisión del dueño).
/// Un id < 1 no puede ser fila de `memories`, así que no puede construirse un [`IdMemoria`] con él
/// y se trata como ausente: el efecto sobre las consultas es el mismo (no casa con nada).
pub(super) fn id_entero_js(args: &Json, campo: &str) -> Option<IdMemoria> {
    entero_js(args, campo).and_then(|n| IdMemoria::nuevo(n).ok())
}

/// Lista de ids de un argumento, filtrada como `filter(Number.isInteger)`: lo que no es un entero
/// (texto, decimales, `null`) se descarta. Ausente: lista vacía. Los enteros < 1 también se
/// descartan por la misma razón que en [`id_entero_js`].
pub(super) fn ids_enteros(args: &Json, campo: &str) -> Vec<IdMemoria> {
    args.campo(campo)
        .and_then(Json::como_lista)
        .unwrap_or_default()
        .iter()
        .filter_map(Json::como_numero)
        .filter(|n| es_entero_js(*n))
        .filter_map(|n| IdMemoria::nuevo(n as i64).ok())
        .collect()
}

/// El objeto `opciones` de un paso, o `null` si falta (`opciones ?? {}`: `campo` sobre `null`
/// no encuentra nada, que es lo mismo que sobre un objeto vacío).
pub(super) fn opciones(args: &Json) -> &Json {
    args.campo("opciones").unwrap_or(&Json::Nulo)
}
