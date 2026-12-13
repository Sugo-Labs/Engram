//! Errores de la sesión WebSocket (del cliente; del servidor, solo en pruebas).

use std::fmt;
use std::io;

use super::CodigoCierre;
use crate::error::ErrorCifra;
use crate::red::conexion::ErrorConexion;
use crate::red::http::ErrorHttp;

/// Fallo de una sesión WebSocket.
#[derive(Debug)]
pub enum ErrorWebSocket {
    /// La URL no es `ws://` ni `wss://`.
    EsquemaNoWs {
        /// La URL rechazada.
        url: String,
    },
    /// No se pudo abrir la conexión (TLS incluido).
    Conexion(ErrorConexion),
    /// La respuesta al apretón no es HTTP válido (o venció su plazo).
    Apreton(ErrorHttp),
    /// El servidor no aceptó el cambio de protocolo (respondió algo distinto de `101`).
    Rechazado {
        /// Estado HTTP recibido.
        estado: u16,
    },
    /// El apretón del otro extremo no prueba que hable WebSocket: la respuesta `101` (`Upgrade`,
    /// `Connection` o `Sec-WebSocket-Accept` ausentes o equivocados, o extensiones o subprotocolos
    /// que no se pidieron) o, del lado servidor, la petición de apertura.
    AceptacionInvalida {
        /// Qué falló.
        detalle: String,
    },
    /// El otro extremo rompió el protocolo; ya se le mandó el cierre con `codigo`.
    Protocolo {
        /// Código de cierre enviado (1002, 1007 o 1009).
        codigo: CodigoCierre,
        /// Qué falló.
        detalle: String,
    },
    /// La conexión se cortó sin la trama de cierre (el 1006 del RFC).
    ConexionPerdida,
    /// La sesión ya está cerrada.
    Cerrado,
    /// Venció el plazo de inactividad de una lectura o escritura (la conexión queda cerrada).
    PlazoVencido,
    /// Error de entrada/salida (la conexión queda cerrada).
    Io(io::Error),
    /// El sistema no dio bytes aleatorios para la clave o la máscara.
    Aleatorio(ErrorCifra),
}

impl ErrorWebSocket {
    pub(super) fn de_io(e: io::Error) -> ErrorWebSocket {
        // `io::ErrorKind` no es exhaustivo: se pregunta por los dos que importan, sin comodín.
        if matches!(
            e.kind(),
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
        ) {
            ErrorWebSocket::PlazoVencido
        } else {
            ErrorWebSocket::Io(e)
        }
    }
}

impl fmt::Display for ErrorWebSocket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorWebSocket::EsquemaNoWs { url } => write!(f, "no es una URL ws(s): {url}"),
            ErrorWebSocket::Conexion(e) => write!(f, "{e}"),
            ErrorWebSocket::Apreton(e) => write!(f, "apretón WebSocket: {e}"),
            ErrorWebSocket::Rechazado { estado } => {
                write!(f, "el servidor rechazó el WebSocket con {estado}")
            }
            ErrorWebSocket::AceptacionInvalida { detalle } => {
                write!(f, "apretón WebSocket no válido: {detalle}")
            }
            ErrorWebSocket::Protocolo { codigo, detalle } => write!(
                f,
                "el otro extremo rompió el protocolo WebSocket ({}): {detalle}",
                codigo.valor()
            ),
            ErrorWebSocket::ConexionPerdida => {
                write!(f, "la conexión se cortó sin trama de cierre")
            }
            ErrorWebSocket::Cerrado => write!(f, "el WebSocket ya está cerrado"),
            ErrorWebSocket::PlazoVencido => write!(f, "venció el plazo de inactividad"),
            ErrorWebSocket::Io(e) => write!(f, "entrada/salida: {e}"),
            ErrorWebSocket::Aleatorio(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ErrorWebSocket {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ErrorWebSocket::Conexion(e) => Some(e),
            ErrorWebSocket::Apreton(e) => Some(e),
            ErrorWebSocket::Io(e) => Some(e),
            ErrorWebSocket::Aleatorio(e) => Some(e),
            ErrorWebSocket::EsquemaNoWs { .. }
            | ErrorWebSocket::Rechazado { .. }
            | ErrorWebSocket::AceptacionInvalida { .. }
            | ErrorWebSocket::Protocolo { .. }
            | ErrorWebSocket::ConexionPerdida
            | ErrorWebSocket::Cerrado
            | ErrorWebSocket::PlazoVencido => None,
        }
    }
}
