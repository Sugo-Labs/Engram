//! Las respuestas JSON del REST: el único sitio que fija su forma (`Content-Type` y cuerpo de error),
//! para que cada ruta no la monte a su manera.

use crate::json::{escribir, objeto, Valor};
use crate::red::http::servidor::RespuestaHttp;

/// `Content-Type` de toda respuesta JSON (sin `charset`, igual que el REST de Node: el
/// diferencial compara cabeceras).
const TIPO_JSON: &str = "application/json";

/// Respuesta JSON con el estado dado. Si el valor no se puede serializar (solo ocurre con una
/// profundidad absurda, imposible en lo que construye el REST) responde `500` con un error fijo
/// en vez de callar.
pub(super) fn json(estado: u16, valor: &Valor) -> RespuestaHttp {
    match escribir(valor) {
        Ok(texto) => RespuestaHttp::nueva(estado, TIPO_JSON, texto.into_bytes()),
        Err(_) => RespuestaHttp::nueva(
            500,
            TIPO_JSON,
            br#"{"error":"respuesta no serializable","isError":true}"#.to_vec(),
        ),
    }
}

/// `{"error": mensaje, "isError": true}` con el estado dado (el `sendError` de Node).
pub(super) fn error_json(estado: u16, mensaje: &str) -> RespuestaHttp {
    json(
        estado,
        &objeto([
            ("error", Valor::Texto(mensaje.to_string())),
            ("isError", Valor::Booleano(true)),
        ]),
    )
}
