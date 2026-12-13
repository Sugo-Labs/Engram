//! Errores del TLS del sistema, comunes a las tres plataformas.

use std::fmt;
use std::io;

/// Por qué el sistema rechazó el certificado del servidor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotivoCertificado {
    /// Caducado o todavía no válido.
    Caducado,
    /// El certificado no es para el nombre pedido.
    NombreDistinto,
    /// La cadena no lleva a una raíz de confianza del sistema (autofirmado incluido).
    RaizNoFiable,
    /// El emisor lo revocó.
    Revocado,
    /// Otro fallo de validación (firma, uso, cadena rota...).
    Otro,
}

impl MotivoCertificado {
    fn texto(self) -> &'static str {
        match self {
            MotivoCertificado::Caducado => "caducado o aún no válido",
            MotivoCertificado::NombreDistinto => "no corresponde al nombre del servidor",
            MotivoCertificado::RaizNoFiable => "su cadena no lleva a una raíz de confianza",
            MotivoCertificado::Revocado => "revocado",
            MotivoCertificado::Otro => "no válido",
        }
    }
}

/// Fallo del TLS del sistema.
#[derive(Debug)]
pub enum ErrorTls {
    /// Esta plataforma no tiene implementación de TLS en el motor.
    PlataformaNoSoportada,
    /// El sistema no ofrece la biblioteca de TLS (Linux sin `libssl` de la serie 3 o 1.1).
    SinBiblioteca {
        /// Qué se buscó y por qué falló.
        detalle: String,
    },
    /// El nombre no vale para TLS: vacío, no ASCII, con nulos o un literal IP (la validación del
    /// certificado y el SNI exigen un nombre DNS).
    NombreInvalido {
        /// El nombre recibido.
        nombre: String,
    },
    /// El sistema rechazó el certificado del servidor. NUNCA se ignora: no existe opción para
    /// saltarse la validación.
    Certificado {
        /// Motivo clasificado.
        motivo: MotivoCertificado,
        /// Código o texto del sistema.
        detalle: String,
    },
    /// No hubo acuerdo de protocolo o cifrado (por ejemplo, un servidor que solo habla TLS 1.0 o
    /// 1.1) o el otro extremo rompió el apretón.
    Negociacion {
        /// Código o texto del sistema.
        detalle: String,
    },
    /// Venció el plazo del apretón.
    PlazoVencido,
    /// Error de entrada/salida del socket.
    Io(io::Error),
    /// Otro error del sistema de TLS.
    Sistema {
        /// Código o texto del sistema.
        detalle: String,
    },
}

impl fmt::Display for ErrorTls {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorTls::PlataformaNoSoportada => {
                write!(f, "esta plataforma no tiene TLS en el motor")
            }
            ErrorTls::SinBiblioteca { detalle } => {
                write!(f, "el sistema no ofrece biblioteca de TLS: {detalle}")
            }
            ErrorTls::NombreInvalido { nombre } => {
                write!(f, "nombre no válido para TLS: «{nombre}»")
            }
            ErrorTls::Certificado { motivo, detalle } => write!(
                f,
                "certificado del servidor rechazado ({}): {detalle}",
                motivo.texto()
            ),
            ErrorTls::Negociacion { detalle } => {
                write!(f, "no se pudo negociar TLS 1.2 o superior: {detalle}")
            }
            ErrorTls::PlazoVencido => write!(f, "venció el plazo del apretón TLS"),
            ErrorTls::Io(e) => write!(f, "entrada/salida: {e}"),
            ErrorTls::Sistema { detalle } => write!(f, "error del sistema de TLS: {detalle}"),
        }
    }
}

impl std::error::Error for ErrorTls {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ErrorTls::Io(e) => Some(e),
            ErrorTls::PlataformaNoSoportada
            | ErrorTls::SinBiblioteca { .. }
            | ErrorTls::NombreInvalido { .. }
            | ErrorTls::Certificado { .. }
            | ErrorTls::Negociacion { .. }
            | ErrorTls::PlazoVencido
            | ErrorTls::Sistema { .. } => None,
        }
    }
}

impl From<ErrorTls> for io::Error {
    /// Un fallo del registro TLS a mitad de conexión llega a quien lee o escribe como error de
    /// entrada/salida: los de E/S se devuelven tal cual y el resto como datos no válidos.
    fn from(e: ErrorTls) -> io::Error {
        match e {
            ErrorTls::Io(io) => io,
            ErrorTls::PlazoVencido => io::Error::new(io::ErrorKind::TimedOut, e),
            otro @ (ErrorTls::PlataformaNoSoportada
            | ErrorTls::SinBiblioteca { .. }
            | ErrorTls::NombreInvalido { .. }
            | ErrorTls::Certificado { .. }
            | ErrorTls::Negociacion { .. }
            | ErrorTls::Sistema { .. }) => io::Error::new(io::ErrorKind::InvalidData, otro),
        }
    }
}
