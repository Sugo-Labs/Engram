//! Códigos `OSStatus` de Secure Transport como `enum` propio y su clasificación. Sin `unsafe`.

use std::io;

use super::ffi::CodigoOs;
use crate::red::tls::{entrada, ErrorTls, MotivoCertificado};

/// `noErr`.
pub(super) const NO_ERR: CodigoOs = 0;
/// `ioErr`: lo devuelven las funciones de E/S ante un error del socket.
pub(super) const ERR_IO: CodigoOs = -36;
/// `errSSLWouldBlock`.
pub(super) const ERR_SSL_WOULD_BLOCK: CodigoOs = -9803;
/// `errSSLClosedNoNotify`: lo devuelve la función de lectura cuando el TCP se acaba.
pub(super) const ERR_SSL_CLOSED_NO_NOTIFY: CodigoOs = -9816;

/// Resultado de una llamada a Secure Transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Estado {
    /// `noErr`.
    Bien,
    /// `errSSLWouldBlock`: el socket no está listo (en modo bloqueante, venció su inactividad).
    Bloquearia,
    /// `errSSLClosedGraceful`: el servidor mandó su aviso de cierre.
    CierreLimpio,
    /// `errSSLClosedAbort` o `errSSLClosedNoNotify`: el TCP se cortó sin aviso.
    CorteSinAviso,
    /// La validación del certificado falló.
    Certificado(MotivoCertificado, CodigoOs),
    /// El protocolo o la negociación fallaron (alertas, versión, cifrados...).
    Negociacion(CodigoOs),
    /// `ioErr`: error del socket (el conducto guarda el `io::Error`).
    Io,
    /// Cualquier otro código.
    Otro(CodigoOs),
}

impl Estado {
    pub(super) fn de(codigo: CodigoOs) -> Estado {
        match codigo {
            NO_ERR => Estado::Bien,
            ERR_SSL_WOULD_BLOCK => Estado::Bloquearia,
            -9805 => Estado::CierreLimpio,
            -9806 | ERR_SSL_CLOSED_NO_NOTIFY => Estado::CorteSinAviso,
            ERR_IO => Estado::Io,
            // errSSLXCertChainInvalid, errSSLUnknownRootCert, errSSLNoRootCert
            -9807 | -9812 | -9813 => Estado::Certificado(MotivoCertificado::RaizNoFiable, codigo),
            // errSSLCertExpired, errSSLCertNotYetValid
            -9814 | -9815 => Estado::Certificado(MotivoCertificado::Caducado, codigo),
            // errSSLHostNameMismatch
            -9843 => Estado::Certificado(MotivoCertificado::NombreDistinto, codigo),
            // errSSLBadCert
            -9808 => Estado::Certificado(MotivoCertificado::Otro, codigo),
            // errSSLProtocol, errSSLNegotiation, errSSLFatalAlert, alertas del servidor
            // (errSSLPeer*: versión, apretón, cifrado...), registros anómalos.
            -9802..=-9800 | -9850..=-9817 => Estado::Negociacion(codigo),
            otro => Estado::Otro(otro),
        }
    }

    /// Error del apretón. `io` es el error del socket que guardó el conducto, si lo hubo.
    pub(super) fn error_de_apreton(self, io: Option<io::Error>) -> ErrorTls {
        match self {
            Estado::Certificado(motivo, codigo) => ErrorTls::Certificado {
                motivo,
                detalle: format!("OSStatus {codigo}"),
            },
            Estado::Negociacion(codigo) => ErrorTls::Negociacion {
                detalle: format!("OSStatus {codigo}"),
            },
            Estado::CierreLimpio | Estado::CorteSinAviso => ErrorTls::Negociacion {
                detalle: "el servidor cerró la conexión durante el apretón".to_string(),
            },
            Estado::Io => match io {
                Some(e) => ErrorTls::Io(e),
                None => ErrorTls::Sistema {
                    detalle: "ioErr sin error del socket".to_string(),
                },
            },
            // Quien llama atiende `Bien` y `Bloquearia`; si llegan aquí, no se esperaban.
            Estado::Bien | Estado::Bloquearia | Estado::Otro(_) => ErrorTls::Sistema {
                detalle: format!("apretón: {self:?}"),
            },
        }
    }

    /// Error de E/S tras el apretón, para quien lee o escribe.
    pub(super) fn a_io(self, io: Option<io::Error>) -> io::Error {
        match self {
            Estado::Bloquearia => entrada::inactividad_vencida(),
            Estado::CierreLimpio => entrada::cerrada_por_el_servidor(),
            Estado::CorteSinAviso => entrada::corte_sin_aviso(),
            Estado::Io => io.unwrap_or_else(|| io::Error::other("ioErr sin error del socket")),
            Estado::Bien | Estado::Certificado(..) | Estado::Negociacion(_) | Estado::Otro(_) => {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("Secure Transport: {self:?}"),
                )
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn clasifica_los_codigos() {
        assert_eq!(Estado::de(0), Estado::Bien);
        assert_eq!(Estado::de(-9803), Estado::Bloquearia);
        assert_eq!(Estado::de(-9805), Estado::CierreLimpio);
        assert_eq!(Estado::de(-9816), Estado::CorteSinAviso);
        assert_eq!(
            Estado::de(-9814),
            Estado::Certificado(MotivoCertificado::Caducado, -9814)
        );
        assert_eq!(
            Estado::de(-9843),
            Estado::Certificado(MotivoCertificado::NombreDistinto, -9843)
        );
        assert_eq!(Estado::de(-9836), Estado::Negociacion(-9836));
        assert_eq!(Estado::de(-50), Estado::Otro(-50));
        assert_eq!(
            Estado::de(-9816).a_io(None).kind(),
            io::ErrorKind::UnexpectedEof
        );
    }
}
