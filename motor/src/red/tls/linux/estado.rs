//! Códigos de OpenSSL como `enum` propios y su clasificación en [`ErrorTls`]. Sin `unsafe`.

use std::ffi::{c_int, c_long};
use std::io;

use crate::red::tls::{entrada, ErrorTls, MotivoCertificado};

/// Lo que dice `SSL_get_error` tras una operación que no devolvió positivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Codigo {
    /// `SSL_ERROR_NONE`: no hubo error (no debería llegar aquí).
    Ninguno,
    /// `SSL_ERROR_SSL`: fallo del protocolo o de la validación; el detalle está en la cola.
    Ssl,
    /// `SSL_ERROR_WANT_READ`: hace falta que el socket tenga datos (o venció su plazo).
    QuiereLeer,
    /// `SSL_ERROR_WANT_WRITE`: hace falta que el socket admita escritura (o venció su plazo).
    QuiereEscribir,
    /// `SSL_ERROR_SYSCALL`: fallo de E/S; con retorno 0, el TCP se cortó sin aviso.
    Syscall,
    /// `SSL_ERROR_ZERO_RETURN`: el otro extremo mandó su aviso de cierre.
    CierreLimpio,
    /// Cualquier otro (operaciones asíncronas o de servidor que este cliente no pide).
    Otro(c_int),
}

impl Codigo {
    pub(super) fn de(codigo: c_int) -> Codigo {
        match codigo {
            0 => Codigo::Ninguno,
            1 => Codigo::Ssl,
            2 => Codigo::QuiereLeer,
            3 => Codigo::QuiereEscribir,
            5 => Codigo::Syscall,
            6 => Codigo::CierreLimpio,
            otro => Codigo::Otro(otro),
        }
    }
}

/// Una operación de OpenSSL que no devolvió positivo, con todo lo necesario para clasificarla.
#[derive(Debug)]
pub(super) struct Fallo {
    pub(super) codigo: Codigo,
    /// Valor devuelto por la operación (0 o negativo).
    pub(super) retorno: c_int,
    /// `errno` justo tras la operación (solo significativo con [`Codigo::Syscall`] y retorno < 0).
    pub(super) os: io::Error,
    /// Cola de errores de OpenSSL, como texto.
    pub(super) cola: String,
}

impl Fallo {
    fn describir(&self) -> String {
        if self.cola.is_empty() {
            format!("{:?} (retorno {})", self.codigo, self.retorno)
        } else {
            self.cola.clone()
        }
    }

    /// El fallo como error de E/S, para quien lee o escribe ya pasado el apretón.
    pub(super) fn a_io(self) -> io::Error {
        match self.codigo {
            Codigo::Syscall if self.retorno < 0 => self.os,
            Codigo::QuiereLeer | Codigo::QuiereEscribir => entrada::inactividad_vencida(),
            Codigo::CierreLimpio => entrada::cerrada_por_el_servidor(),
            Codigo::Syscall => entrada::corte_sin_aviso(),
            Codigo::Ssl | Codigo::Ninguno | Codigo::Otro(_) => {
                io::Error::new(io::ErrorKind::InvalidData, self.describir())
            }
        }
    }
}

/// Clasifica un fallo del apretón. `verificacion` es el resultado de validar el certificado
/// (`None` si fue bien): si falló, ese es el motivo, por encima de lo que diga la cola.
pub(super) fn error_de_apreton(fallo: Fallo, verificacion: Option<(c_long, String)>) -> ErrorTls {
    if let Some((codigo, texto)) = verificacion {
        return certificado(codigo, &texto);
    }
    match fallo.codigo {
        Codigo::Ssl => ErrorTls::Negociacion {
            detalle: fallo.describir(),
        },
        Codigo::Syscall if fallo.retorno < 0 => ErrorTls::Io(fallo.os),
        Codigo::Syscall | Codigo::CierreLimpio => ErrorTls::Negociacion {
            detalle: "el servidor cerró la conexión durante el apretón".to_string(),
        },
        // Quien llama atiende las esperas; si llegan aquí, es un estado que no se esperaba.
        Codigo::QuiereLeer | Codigo::QuiereEscribir | Codigo::Ninguno | Codigo::Otro(_) => {
            ErrorTls::Sistema {
                detalle: format!("apretón: {}", fallo.describir()),
            }
        }
    }
}

/// Error de un certificado rechazado con el código `X509_V_ERR_*` y su texto.
pub(super) fn certificado(codigo: c_long, texto: &str) -> ErrorTls {
    ErrorTls::Certificado {
        motivo: motivo_de(codigo),
        detalle: format!("{texto} (X509_V_ERR {codigo})"),
    }
}

/// Motivo de un código `X509_V_ERR_*`.
fn motivo_de(codigo: c_long) -> MotivoCertificado {
    match codigo {
        // CERT_NOT_YET_VALID, CERT_HAS_EXPIRED
        9 | 10 => MotivoCertificado::Caducado,
        // UNABLE_TO_GET_ISSUER_CERT, DEPTH_ZERO_SELF_SIGNED_CERT, SELF_SIGNED_CERT_IN_CHAIN,
        // UNABLE_TO_GET_ISSUER_CERT_LOCALLY, UNABLE_TO_VERIFY_LEAF_SIGNATURE, CERT_UNTRUSTED
        2 | 18 | 19 | 20 | 21 | 27 => MotivoCertificado::RaizNoFiable,
        // CERT_REVOKED
        23 => MotivoCertificado::Revocado,
        // HOSTNAME_MISMATCH
        62 => MotivoCertificado::NombreDistinto,
        _ => MotivoCertificado::Otro,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn fallo(codigo: c_int, retorno: c_int) -> Fallo {
        Fallo {
            codigo: Codigo::de(codigo),
            retorno,
            os: io::Error::from_raw_os_error(104),
            cola: String::new(),
        }
    }

    #[test]
    fn la_validacion_manda_sobre_la_cola() {
        let e = error_de_apreton(fallo(1, -1), Some((10, "certificate has expired".into())));
        assert!(matches!(
            e,
            ErrorTls::Certificado {
                motivo: MotivoCertificado::Caducado,
                ..
            }
        ));
        for (codigo, motivo) in [
            (62, MotivoCertificado::NombreDistinto),
            (18, MotivoCertificado::RaizNoFiable),
            (20, MotivoCertificado::RaizNoFiable),
            (23, MotivoCertificado::Revocado),
            (7, MotivoCertificado::Otro),
        ] {
            assert_eq!(motivo_de(codigo), motivo, "{codigo}");
        }
    }

    #[test]
    fn fallos_sin_validacion() {
        assert!(matches!(
            error_de_apreton(fallo(1, -1), None),
            ErrorTls::Negociacion { .. }
        ));
        assert!(matches!(
            error_de_apreton(fallo(5, -1), None),
            ErrorTls::Io(_)
        ));
        assert!(matches!(
            error_de_apreton(fallo(5, 0), None),
            ErrorTls::Negociacion { .. }
        ));
        assert_eq!(fallo(2, -1).a_io().kind(), io::ErrorKind::TimedOut);
        assert_eq!(fallo(5, 0).a_io().kind(), io::ErrorKind::UnexpectedEof);
        assert_eq!(Codigo::de(9), Codigo::Otro(9));
    }
}
