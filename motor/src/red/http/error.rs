//! Errores del cliente HTTP.

use std::fmt;
use std::io;

use crate::red::conexion::ErrorConexion;
use crate::red::url::ErrorUrl;

/// Fallo de una petición HTTP. Un estado 4xx o 5xx NO es un error de [`super::pedir`] (llega en
/// la respuesta, como en `fetch`); sí lo es en [`super::descargar`], que solo acepta éxito.
#[derive(Debug)]
pub enum ErrorHttp {
    /// La URL (o el destino de una redirección) no es válida.
    Url(ErrorUrl),
    /// La URL no es `http://` ni `https://`.
    EsquemaNoHttp {
        /// La URL rechazada.
        url: String,
    },
    /// No se pudo abrir la conexión (TLS incluido).
    Conexion(ErrorConexion),
    /// Error de entrada/salida a mitad del intercambio.
    Io(io::Error),
    /// Venció el plazo de inactividad o el total.
    PlazoVencido,
    /// Nombre o valor de cabecera no válido (vacío, con caracteres prohibidos o saltos de línea).
    CabeceraNoValida {
        /// Nombre de la cabecera.
        nombre: String,
    },
    /// La cabecera la pone el propio cliente y no se puede fijar desde fuera.
    CabeceraReservada {
        /// Nombre de la cabecera.
        nombre: String,
    },
    /// La respuesta no sigue HTTP/1.x.
    RespuestaMalFormada {
        /// Qué falló.
        detalle: String,
    },
    /// La cabeza de la respuesta pasa del tope.
    CabezaDemasiadoGrande,
    /// `Content-Length` y `Transfer-Encoding` a la vez, o longitudes contradictorias: un cuerpo
    /// ambiguo se rechaza (es la puerta del contrabando de peticiones).
    CuerpoAmbiguo,
    /// Codificación de transferencia o de contenido que el cliente no pidió ni entiende.
    CodificacionNoSoportada {
        /// El valor recibido.
        valor: String,
    },
    /// El cuerpo pasa del tope en memoria.
    RespuestaDemasiadoGrande {
        /// El tope en bytes.
        tope: usize,
    },
    /// La descarga declara o supera más bytes que el tope que pidió quien descarga (el tamaño del
    /// manifiesto firmado): un canal o una redirección hostiles no pueden llenar el disco.
    DescargaDemasiadoGrande {
        /// El tope en bytes del fichero completo.
        tope: u64,
    },
    /// La conexión se cortó antes de terminar el cuerpo.
    CuerpoCortado {
        /// Bytes recibidos del cuerpo.
        recibidos: u64,
    },
    /// Se pasó del tope de redirecciones.
    DemasiadasRedirecciones {
        /// El tope.
        tope: u8,
    },
    /// Una redirección pedía bajar de `https` a `http`.
    RedireccionInsegura {
        /// El destino rechazado.
        destino: String,
    },
    /// Una redirección 307/308 pedía reenviar el cuerpo de un POST a OTRO origen: se rechaza
    /// porque el cuerpo puede llevar una credencial (clave de alta, firma) que no es para ese
    /// destino.
    RedireccionConCuerpoAOtroOrigen {
        /// El destino rechazado.
        destino: String,
    },
    /// Redirección sin cabecera `Location`.
    RedireccionSinDestino {
        /// Estado de la redirección.
        estado: u16,
    },
    /// Estado distinto de éxito en una descarga.
    EstadoNoExitoso {
        /// Estado recibido.
        estado: u16,
    },
    /// La respuesta a una petición de rango no casa con lo pedido.
    RangoNoValido {
        /// Qué falló.
        detalle: String,
    },
    /// El destino de una descarga no aceptó los datos.
    Destino(io::Error),
}

impl ErrorHttp {
    /// Traduce un error de entrada/salida del intercambio: un plazo vencido tiene su variante.
    pub(crate) fn de_io(e: io::Error) -> ErrorHttp {
        match e.kind() {
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => ErrorHttp::PlazoVencido,
            _ => ErrorHttp::Io(e),
        }
    }
}

impl fmt::Display for ErrorHttp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorHttp::Url(e) => write!(f, "{e}"),
            ErrorHttp::EsquemaNoHttp { url } => write!(f, "no es una URL http(s): {url}"),
            ErrorHttp::Conexion(e) => write!(f, "{e}"),
            ErrorHttp::Io(e) => write!(f, "entrada/salida: {e}"),
            ErrorHttp::PlazoVencido => write!(f, "venció el plazo de la petición"),
            ErrorHttp::CabeceraNoValida { nombre } => write!(f, "cabecera no válida: «{nombre}»"),
            ErrorHttp::CabeceraReservada { nombre } => {
                write!(f, "la cabecera «{nombre}» la pone el cliente")
            }
            ErrorHttp::RespuestaMalFormada { detalle } => {
                write!(f, "respuesta HTTP mal formada: {detalle}")
            }
            ErrorHttp::CabezaDemasiadoGrande => {
                write!(f, "la cabecera de la respuesta pasa del tope")
            }
            ErrorHttp::CuerpoAmbiguo => write!(f, "la longitud del cuerpo es ambigua"),
            ErrorHttp::CodificacionNoSoportada { valor } => {
                write!(f, "codificación no soportada: «{valor}»")
            }
            ErrorHttp::RespuestaDemasiadoGrande { tope } => {
                write!(f, "la respuesta pasa del tope de {tope} bytes")
            }
            ErrorHttp::CuerpoCortado { recibidos } => {
                write!(
                    f,
                    "la conexión se cortó a mitad del cuerpo ({recibidos} bytes)"
                )
            }
            ErrorHttp::DescargaDemasiadoGrande { tope } => {
                write!(f, "la descarga pasa del tope de {tope} bytes")
            }
            ErrorHttp::DemasiadasRedirecciones { tope } => {
                write!(f, "más de {tope} redirecciones")
            }
            ErrorHttp::RedireccionInsegura { destino } => {
                write!(f, "redirección de https a http rechazada: {destino}")
            }
            ErrorHttp::RedireccionConCuerpoAOtroOrigen { destino } => {
                write!(
                    f,
                    "redirección con cuerpo a otro origen rechazada: {destino}"
                )
            }
            ErrorHttp::RedireccionSinDestino { estado } => {
                write!(f, "redirección {estado} sin cabecera Location")
            }
            ErrorHttp::EstadoNoExitoso { estado } => write!(f, "el servidor respondió {estado}"),
            ErrorHttp::RangoNoValido { detalle } => write!(f, "rango no válido: {detalle}"),
            ErrorHttp::Destino(e) => write!(f, "no se pudo escribir la descarga: {e}"),
        }
    }
}

impl std::error::Error for ErrorHttp {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ErrorHttp::Url(e) => Some(e),
            ErrorHttp::Conexion(e) => Some(e),
            ErrorHttp::Io(e) | ErrorHttp::Destino(e) => Some(e),
            ErrorHttp::EsquemaNoHttp { .. }
            | ErrorHttp::PlazoVencido
            | ErrorHttp::CabeceraNoValida { .. }
            | ErrorHttp::CabeceraReservada { .. }
            | ErrorHttp::RespuestaMalFormada { .. }
            | ErrorHttp::CabezaDemasiadoGrande
            | ErrorHttp::CuerpoAmbiguo
            | ErrorHttp::CodificacionNoSoportada { .. }
            | ErrorHttp::RespuestaDemasiadoGrande { .. }
            | ErrorHttp::DescargaDemasiadoGrande { .. }
            | ErrorHttp::CuerpoCortado { .. }
            | ErrorHttp::DemasiadasRedirecciones { .. }
            | ErrorHttp::RedireccionInsegura { .. }
            | ErrorHttp::RedireccionConCuerpoAOtroOrigen { .. }
            | ErrorHttp::RedireccionSinDestino { .. }
            | ErrorHttp::EstadoNoExitoso { .. }
            | ErrorHttp::RangoNoValido { .. } => None,
        }
    }
}

impl From<ErrorUrl> for ErrorHttp {
    fn from(e: ErrorUrl) -> ErrorHttp {
        ErrorHttp::Url(e)
    }
}
