//! Apretón de apertura (RFC 6455 §4): del lado cliente, la petición `Upgrade` con su clave
//! aleatoria y la comprobación de la respuesta `101`, `Sec-WebSocket-Accept` incluido; del lado
//! servidor (solo pruebas), la comprobación de esa petición y la respuesta `101`.

use super::ErrorWebSocket;
use crate::cifra::{base64_codificar, bytes_aleatorios, sha1};
use crate::red::http::{cabeza_de_peticion, Cabeceras, Cabeza};
use crate::red::url::Url;

/// GUID fijo del RFC 6455 §1.3 que se concatena a la clave.
const GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// `Sec-WebSocket-Key`: 16 bytes aleatorios en base64.
pub(super) fn clave() -> Result<String, ErrorWebSocket> {
    bytes_aleatorios(16)
        .map(|b| base64_codificar(&b))
        .map_err(ErrorWebSocket::Aleatorio)
}

/// `Sec-WebSocket-Accept` que debe devolver el servidor para `clave`.
pub(super) fn aceptacion(clave: &str) -> String {
    base64_codificar(&sha1(format!("{clave}{GUID}").as_bytes()))
}

/// Cabeza de la petición de apertura.
pub(super) fn peticion(url: &Url, clave: &str, agente: &str) -> Vec<u8> {
    cabeza_de_peticion(
        "GET",
        url,
        &[
            ("User-Agent", agente),
            ("Upgrade", "websocket"),
            ("Connection", "Upgrade"),
            ("Sec-WebSocket-Key", clave),
            ("Sec-WebSocket-Version", "13"),
        ],
    )
}

/// Comprueba la respuesta del servidor (RFC 6455 §4.1, pasos 1 a 6 del cliente).
pub(super) fn comprobar(cabeza: &Cabeza, clave: &str) -> Result<(), ErrorWebSocket> {
    if cabeza.estado != 101 {
        return Err(ErrorWebSocket::Rechazado {
            estado: cabeza.estado,
        });
    }
    let c = &cabeza.cabeceras;
    cambio_a_websocket(c)?;
    if c.obtener("sec-websocket-accept").map(str::trim) != Some(aceptacion(clave).as_str()) {
        return Err(invalida("Sec-WebSocket-Accept ausente o equivocado"));
    }
    for no_pedida in ["sec-websocket-extensions", "sec-websocket-protocol"] {
        if c.obtener(no_pedida).is_some() {
            return Err(invalida(&format!(
                "el servidor impuso «{no_pedida}» sin pedirlo"
            )));
        }
    }
    Ok(())
}

fn invalida(detalle: &str) -> ErrorWebSocket {
    ErrorWebSocket::AceptacionInvalida {
        detalle: detalle.to_string(),
    }
}

/// `Upgrade: websocket` y `Connection: Upgrade`: lo que exigen por igual la petición y la respuesta
/// del apretón (RFC 6455 §4.1 y §4.2.1).
fn cambio_a_websocket(c: &Cabeceras) -> Result<(), ErrorWebSocket> {
    if !c
        .obtener("upgrade")
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("websocket"))
    {
        return Err(invalida("falta «Upgrade: websocket»"));
    }
    let conexion_upgrade = c
        .todas("connection")
        .flat_map(|v| v.split(','))
        .any(|t| t.trim().eq_ignore_ascii_case("upgrade"));
    if !conexion_upgrade {
        return Err(invalida("falta «Connection: Upgrade»"));
    }
    Ok(())
}

/// La clave del cliente si `peticion` es una apertura WebSocket válida (RFC 6455 §4.2.1): `GET`,
/// cambio de protocolo, versión 13 y una clave de 16 bytes en base64.
#[cfg(any(test, feature = "servidor-ws-de-pruebas"))]
pub(super) fn clave_de_la_peticion(
    peticion: &crate::red::http::servidor::PeticionHttp,
) -> Result<String, ErrorWebSocket> {
    use crate::cifra::base64_decodificar;
    use crate::red::http::servidor::MetodoHttp;

    if peticion.metodo != MetodoHttp::Get {
        return Err(invalida("la apertura no es un GET"));
    }
    let c = &peticion.cabeceras;
    cambio_a_websocket(c)?;
    if c.obtener("sec-websocket-version").map(str::trim) != Some("13") {
        return Err(invalida("falta «Sec-WebSocket-Version: 13»"));
    }
    let clave = c.obtener("sec-websocket-key").map(str::trim).unwrap_or("");
    if !base64_decodificar(clave).is_ok_and(|b| b.len() == 16) {
        return Err(invalida("Sec-WebSocket-Key ausente o que no son 16 bytes"));
    }
    Ok(clave.to_string())
}

/// Cabeza de la respuesta `101` que acepta la apertura de `clave` (sin extensiones ni
/// subprotocolos, que nunca se negocian).
#[cfg(any(test, feature = "servidor-ws-de-pruebas"))]
pub(super) fn respuesta(clave: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        aceptacion(clave)
    )
    .into_bytes()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn aceptacion_del_ejemplo_del_rfc() {
        assert_eq!(
            aceptacion("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn la_clave_son_16_bytes_aleatorios() {
        let a = clave().unwrap();
        assert_eq!(a.len(), 24);
        assert!(a.ends_with("=="));
        assert_ne!(a, clave().unwrap());
    }
}
