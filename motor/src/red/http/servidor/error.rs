//! Errores del servidor HTTP: lo que puede salir mal al leer UNA petición y cómo se traduce a
//! respuesta. Es el único sitio que sabe qué estado HTTP corresponde a cada fallo de lectura.

use std::fmt;
use std::io;

use super::respuesta::RespuestaHttp;

/// Por qué no se pudo leer una petición entera.
#[derive(Debug)]
pub enum ErrorPeticion {
    /// El cliente cerró entre dos peticiones: fin normal de una conexión persistente.
    Cerrada,
    /// El cliente se fue a mitad de una petición: no hay a quién responder.
    Interrumpida,
    /// Sintaxis de HTTP incorrecta (línea de petición, cabecera, `Content-Length`, `Host`...).
    Malformada(&'static str),
    /// La línea de petición pasa del tope.
    UriDemasiadoLarga,
    /// Las cabeceras pasan del tope de bytes o de cantidad.
    CabecerasDemasiadoGrandes,
    /// Versión distinta de HTTP/1.0 y HTTP/1.1.
    VersionNoSoportada,
    /// `Transfer-Encoding` en la petición: el panel no lo usa y aceptarlo abre la puerta al
    /// contrabando de peticiones, así que no se implementa.
    CodificacionNoSoportada,
    /// El cuerpo anunciado pasa del tope.
    CuerpoDemasiadoGrande {
        /// El tope en bytes.
        tope: usize,
    },
    /// Venció el plazo para recibir la petición entera.
    PlazoVencido,
    /// Fallo de entrada/salida del socket.
    Io(io::Error),
}

impl ErrorPeticion {
    /// La respuesta que merece este fallo, o `None` si ya no hay nadie al otro lado. Siempre se
    /// cierra la conexión después: tras una petición mal formada el límite de la siguiente es
    /// incierto.
    pub fn respuesta(&self) -> Option<RespuestaHttp> {
        let (estado, texto) = match self {
            ErrorPeticion::Cerrada | ErrorPeticion::Interrumpida | ErrorPeticion::Io(_) => {
                return None
            }
            ErrorPeticion::Malformada(_) => (400, "Petición mal formada."),
            ErrorPeticion::UriDemasiadoLarga => (414, "Ruta demasiado larga."),
            ErrorPeticion::CabecerasDemasiadoGrandes => (431, "Cabeceras demasiado grandes."),
            ErrorPeticion::VersionNoSoportada => (505, "Versión de HTTP no soportada."),
            ErrorPeticion::CodificacionNoSoportada => {
                (501, "Transfer-Encoding no soportado: usa Content-Length.")
            }
            ErrorPeticion::CuerpoDemasiadoGrande { .. } => (413, "Cuerpo demasiado grande."),
            ErrorPeticion::PlazoVencido => (408, "Plazo de la petición agotado."),
        };
        Some(RespuestaHttp::texto(estado, texto))
    }
}

impl fmt::Display for ErrorPeticion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorPeticion::Cerrada => write!(f, "conexión cerrada por el cliente"),
            ErrorPeticion::Interrumpida => write!(f, "el cliente se fue a mitad de la petición"),
            ErrorPeticion::Malformada(que) => write!(f, "petición mal formada: {que}"),
            ErrorPeticion::UriDemasiadoLarga => write!(f, "la línea de petición pasa del tope"),
            ErrorPeticion::CabecerasDemasiadoGrandes => write!(f, "cabeceras por encima del tope"),
            ErrorPeticion::VersionNoSoportada => write!(f, "versión de HTTP no soportada"),
            ErrorPeticion::CodificacionNoSoportada => write!(f, "Transfer-Encoding no soportado"),
            ErrorPeticion::CuerpoDemasiadoGrande { tope } => {
                write!(f, "cuerpo por encima del tope de {tope} bytes")
            }
            ErrorPeticion::PlazoVencido => write!(f, "venció el plazo de la petición"),
            ErrorPeticion::Io(e) => write!(f, "entrada/salida: {e}"),
        }
    }
}

impl std::error::Error for ErrorPeticion {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ErrorPeticion::Io(e) => Some(e),
            ErrorPeticion::Cerrada
            | ErrorPeticion::Interrumpida
            | ErrorPeticion::Malformada(_)
            | ErrorPeticion::UriDemasiadoLarga
            | ErrorPeticion::CabecerasDemasiadoGrandes
            | ErrorPeticion::VersionNoSoportada
            | ErrorPeticion::CodificacionNoSoportada
            | ErrorPeticion::CuerpoDemasiadoGrande { .. }
            | ErrorPeticion::PlazoVencido => None,
        }
    }
}

/// Por qué no se pudo arrancar el servidor.
#[derive(Debug)]
pub enum ErrorServidor {
    /// No se pudo enlazar el puerto (`kind() == AddrInUse` si está ocupado).
    Enlazar(io::Error),
    /// No se pudo crear el hilo de aceptación.
    Hilo(io::Error),
}

impl fmt::Display for ErrorServidor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorServidor::Enlazar(e) => write!(f, "no se pudo enlazar el puerto: {e}"),
            ErrorServidor::Hilo(e) => write!(f, "no se pudo crear el hilo de aceptación: {e}"),
        }
    }
}

impl std::error::Error for ErrorServidor {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ErrorServidor::Enlazar(e) | ErrorServidor::Hilo(e) => Some(e),
        }
    }
}
