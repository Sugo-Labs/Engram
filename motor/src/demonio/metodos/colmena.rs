//! Los métodos `admin.colmena.*`: lo que la consola (`engram colmena …`) le pide al enlace único
//! del demonio. Nada de esto abre un segundo nodo: preguntar, avalar y recargar usan el enlace del
//! puente ([`crate::demonio::colmena::ColmenaDelDemonio`]), que es quien decide la fase.
//!
//! - `admin.colmena.preguntar {query, timeout_ms?}`: el demonio embebe (el modelo es suyo), pregunta
//!   por el relé esperando el resultado COMPLETO, descarta lo que el corpus propio ya tiene y
//!   devuelve la forma de [`ConsultaResuelta`]. Sin enlace no es un error del protocolo: es un
//!   `estado:"error"` con el motivo, para que la consola lo cuente tal cual.
//! - `admin.colmena.avalar {ask_id, from_owner}`: el aval de una entrega recibida
//!   ([`RespuestaDeAval`]).
//! - `admin.colmena.reconectar {}`: tras un alta o una baja (que la consola hace sobre el fichero de
//!   identidad, sin que la clave de canje ni la privada pasen por aquí), relee la identidad y deja
//!   el enlace como toca.
//!
//! Puerta pública: [`preguntar`], [`avalar`] y [`reconectar`].

use std::time::Duration;

use crate::colmena::consulta::{ConsultaResuelta, EstadoDeLaConsulta, RespuestaDeAval};
use crate::demonio::reparto::{Peticion, Resultado};
use crate::error::ErrorTuberia;
use crate::json::Valor;

/// Tope de `timeout_ms`: el máximo del catálogo para la ventana de la pregunta.
const MAX_TIMEOUT_MS: f64 = 120_000.0;

/// Un parámetro de texto no vacío, o `bad_request` con su nombre.
fn texto_obligatorio<'a>(p: &'a Peticion, nombre: &str) -> Result<&'a str, ErrorTuberia> {
    match p.params.campo(nombre) {
        Some(Valor::Texto(t)) if !t.trim().is_empty() => Ok(t.as_str()),
        _ => Err(ErrorTuberia::BadRequest(format!("falta params.{nombre}"))),
    }
}

/// La ventana pedida: entero entre 1 y [`MAX_TIMEOUT_MS`] ms, o nada si no se dio.
fn ventana_pedida(p: &Peticion) -> Result<Option<Duration>, ErrorTuberia> {
    match p.params.campo("timeout_ms") {
        None | Some(Valor::Nulo) => Ok(None),
        Some(Valor::Numero(n)) if n.fract() == 0.0 && (1.0..=MAX_TIMEOUT_MS).contains(n) => {
            Ok(Some(Duration::from_millis(*n as u64)))
        }
        Some(_) => Err(ErrorTuberia::BadRequest(format!(
            "params.timeout_ms debe ser un entero de 1 a {MAX_TIMEOUT_MS} ms"
        ))),
    }
}

/// `admin.colmena.preguntar`.
///
/// # Errors
///
/// [`ErrorTuberia::BadRequest`] si falta `query` o `timeout_ms` no es un entero válido;
/// [`ErrorTuberia::Internal`] si no se puede embeber la consulta.
pub fn preguntar(p: &Peticion) -> Resultado {
    let consulta = texto_obligatorio(p, "query")?;
    let ventana = ventana_pedida(p)?;
    // Mientras no baje a 0 la descarga de modelos no libera el embebedor que se está usando.
    let _despacho = p.estado.despacho();
    let vector = p
        .estado
        .opciones
        .consultas
        .0
        .vector_de_consulta(consulta)
        .map_err(|e| ErrorTuberia::Internal(format!("no se pudo embeber la consulta: {e}")))?;
    let respuesta = p
        .estado
        .colmena
        .consultar(vector, ventana, p.estado)
        .unwrap_or_else(|motivo| {
            ConsultaResuelta::sin_entregas(EstadoDeLaConsulta::Error(motivo), None)
        });
    Ok(respuesta.a_json())
}

/// `admin.colmena.avalar`.
///
/// # Errors
///
/// [`ErrorTuberia::BadRequest`] si falta `ask_id` o `from_owner`.
pub fn avalar(p: &Peticion) -> Resultado {
    let ask_id = texto_obligatorio(p, "ask_id")?;
    let dueno = texto_obligatorio(p, "from_owner")?;
    let respuesta = p
        .estado
        .colmena
        .avalar(ask_id, dueno)
        .unwrap_or_else(RespuestaDeAval::sin_enlace);
    Ok(respuesta.a_json())
}

/// `admin.colmena.reconectar`.
///
/// # Errors
///
/// [`ErrorTuberia::ShuttingDown`] con el motivo si el demonio se está apagando o no tiene su
/// estado.
pub fn reconectar(p: &Peticion) -> Resultado {
    p.estado
        .colmena
        .recargar()
        .map(|r| r.a_json())
        .map_err(ErrorTuberia::ShuttingDown)
}
