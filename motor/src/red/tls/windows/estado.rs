//! Traducción de los códigos de SChannel a `enum` propios: el estado de cada llamada y el tipo de
//! cada búfer de vuelta. Quien los recibe los atiende con `match` SIN comodín, caso a caso: un
//! estado nuevo no compila hasta que alguien decide qué hacer con él.
//!
//! También es el único sitio que clasifica un fallo como de certificado, de negociación o del
//! sistema.

use super::ffi::{
    CodigoSspi, SECBUFFER_ALERT, SECBUFFER_DATA, SECBUFFER_EMPTY, SECBUFFER_EXTRA,
    SECBUFFER_MISSING, SECBUFFER_STREAM_HEADER, SECBUFFER_STREAM_TRAILER, SECBUFFER_TOKEN,
};
use crate::red::tls::{ErrorTls, MotivoCertificado};

// Códigos informativos (positivos) y de error (negativos) que se distinguen. Los de error se
// escriben como `u32` del SDK y se reinterpretan: es su representación de bits.
const SEC_I_CONTINUE_NEEDED: CodigoSspi = 0x0009_0312;
const SEC_I_CONTEXT_EXPIRED: CodigoSspi = 0x0009_0317;
const SEC_I_INCOMPLETE_CREDENTIALS: CodigoSspi = 0x0009_0320;
const SEC_I_RENEGOTIATE: CodigoSspi = 0x0009_0321;
const SEC_E_INCOMPLETE_MESSAGE: CodigoSspi = 0x8009_0318_u32 as i32;

/// Estado de una llamada a SChannel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Estado {
    /// `SEC_E_OK`.
    Ok,
    /// `SEC_I_CONTINUE_NEEDED`: el apretón sigue; hay que enviar lo que dejó y leer más.
    ContinuarNegociacion,
    /// `SEC_E_INCOMPLETE_MESSAGE`: faltan bytes del registro o del mensaje de apretón.
    MensajeIncompleto,
    /// `SEC_I_RENEGOTIATE`: el servidor pide volver al lazo de apretón (renegociación en TLS 1.2,
    /// mensajes posteriores al apretón como los tickets de sesión en TLS 1.3).
    Renegociar,
    /// `SEC_I_CONTEXT_EXPIRED`: el servidor mandó el aviso de cierre (`close_notify`).
    ContextoCaducado,
    /// `SEC_I_INCOMPLETE_CREDENTIALS`: el servidor pide certificado de cliente.
    CredencialesIncompletas,
    /// Otro código informativo que no se espera.
    Aviso(CodigoSspi),
    /// Cualquier código de error.
    Fallo(CodigoSspi),
}

impl Estado {
    pub(super) fn de(codigo: CodigoSspi) -> Estado {
        match codigo {
            0 => Estado::Ok,
            SEC_I_CONTINUE_NEEDED => Estado::ContinuarNegociacion,
            SEC_E_INCOMPLETE_MESSAGE => Estado::MensajeIncompleto,
            SEC_I_RENEGOTIATE => Estado::Renegociar,
            SEC_I_CONTEXT_EXPIRED => Estado::ContextoCaducado,
            SEC_I_INCOMPLETE_CREDENTIALS => Estado::CredencialesIncompletas,
            c if c < 0 => Estado::Fallo(c),
            c => Estado::Aviso(c),
        }
    }
}

/// Tipo de un búfer que devuelve SChannel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TipoBufer {
    /// `SECBUFFER_EMPTY`.
    Vacio,
    /// `SECBUFFER_DATA`: texto en claro descifrado (dentro del búfer de entrada).
    Datos,
    /// `SECBUFFER_TOKEN`.
    Token,
    /// `SECBUFFER_MISSING`: cuántos bytes faltan (orientativo).
    Faltan,
    /// `SECBUFFER_EXTRA`: bytes del final de la entrada que no se procesaron.
    Sobrante,
    /// `SECBUFFER_STREAM_HEADER`.
    Cabecera,
    /// `SECBUFFER_STREAM_TRAILER`.
    Cola,
    /// `SECBUFFER_ALERT`.
    Alerta,
    /// Cualquier otro.
    Otro(u32),
}

impl TipoBufer {
    pub(super) fn de(tipo: u32) -> TipoBufer {
        match tipo {
            SECBUFFER_EMPTY => TipoBufer::Vacio,
            SECBUFFER_DATA => TipoBufer::Datos,
            SECBUFFER_TOKEN => TipoBufer::Token,
            SECBUFFER_MISSING => TipoBufer::Faltan,
            SECBUFFER_EXTRA => TipoBufer::Sobrante,
            SECBUFFER_STREAM_HEADER => TipoBufer::Cabecera,
            SECBUFFER_STREAM_TRAILER => TipoBufer::Cola,
            SECBUFFER_ALERT => TipoBufer::Alerta,
            otro => TipoBufer::Otro(otro),
        }
    }
}

/// Clasifica un código de error de SChannel.
pub(super) fn error_de(codigo: CodigoSspi) -> ErrorTls {
    let detalle = describir(codigo);
    // Códigos del SDK (winerror.h) como `u32` para leerlos tal cual vienen documentados.
    match codigo as u32 {
        0x8009_0325 | 0x800B_0109 | 0x800B_010A => ErrorTls::Certificado {
            motivo: MotivoCertificado::RaizNoFiable,
            detalle,
        },
        0x8009_0328 | 0x800B_0101 => ErrorTls::Certificado {
            motivo: MotivoCertificado::Caducado,
            detalle,
        },
        0x8009_0322 | 0x800B_010F => ErrorTls::Certificado {
            motivo: MotivoCertificado::NombreDistinto,
            detalle,
        },
        0x8009_2010 => ErrorTls::Certificado {
            motivo: MotivoCertificado::Revocado,
            detalle,
        },
        0x8009_0327 | 0x8009_0349 | 0x800B_0110 | 0x8009_6004 | 0x800B_010E => {
            ErrorTls::Certificado {
                motivo: MotivoCertificado::Otro,
                detalle,
            }
        }
        0x8009_0326 | 0x8009_0331 | 0x8009_0302 | 0x8009_0308 | 0x8009_030F | 0x8009_0330
        | 0x8009_0304 => ErrorTls::Negociacion { detalle },
        _ => ErrorTls::Sistema { detalle },
    }
}

/// Error de un estado que no tiene sentido en el punto donde llegó.
pub(super) fn inesperado(donde: &str, estado: Estado) -> ErrorTls {
    ErrorTls::Sistema {
        detalle: format!("estado inesperado de SChannel en {donde}: {estado:?}"),
    }
}

fn describir(codigo: CodigoSspi) -> String {
    let nombre = match codigo as u32 {
        0x8009_0325 => "SEC_E_UNTRUSTED_ROOT",
        0x800B_0109 => "CERT_E_UNTRUSTEDROOT",
        0x800B_010A => "CERT_E_CHAINING",
        0x8009_0328 => "SEC_E_CERT_EXPIRED",
        0x800B_0101 => "CERT_E_EXPIRED",
        0x8009_0322 => "SEC_E_WRONG_PRINCIPAL",
        0x800B_010F => "CERT_E_CN_NO_MATCH",
        0x8009_2010 => "CRYPT_E_REVOKED",
        0x8009_0327 => "SEC_E_CERT_UNKNOWN",
        0x8009_0349 => "SEC_E_CERT_WRONG_USAGE",
        0x800B_0110 => "CERT_E_WRONG_USAGE",
        0x8009_6004 => "TRUST_E_CERT_SIGNATURE",
        0x800B_010E => "CERT_E_REVOCATION_FAILURE",
        0x8009_0326 => "SEC_E_ILLEGAL_MESSAGE",
        0x8009_0331 => "SEC_E_ALGORITHM_MISMATCH",
        0x8009_0302 => "SEC_E_UNSUPPORTED_FUNCTION",
        0x8009_0308 => "SEC_E_INVALID_TOKEN",
        0x8009_030F => "SEC_E_MESSAGE_ALTERED",
        0x8009_0330 => "SEC_E_DECRYPT_FAILURE",
        0x8009_0304 => "SEC_E_INTERNAL_ERROR",
        0x8009_030D => "SEC_E_UNKNOWN_CREDENTIALS",
        0x8009_030E => "SEC_E_NO_CREDENTIALS",
        0x8009_0317 => "SEC_E_CONTEXT_EXPIRED",
        0x8009_0301 => "SEC_E_INVALID_HANDLE",
        _ => "",
    };
    if nombre.is_empty() {
        format!("SECURITY_STATUS 0x{:08X}", codigo as u32)
    } else {
        format!("{nombre} (0x{:08X})", codigo as u32)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn traduce_los_estados_que_se_atienden() {
        assert_eq!(Estado::de(0), Estado::Ok);
        assert_eq!(Estado::de(0x0009_0312), Estado::ContinuarNegociacion);
        assert_eq!(
            Estado::de(0x8009_0318_u32 as i32),
            Estado::MensajeIncompleto
        );
        assert_eq!(Estado::de(0x0009_0321), Estado::Renegociar);
        assert_eq!(Estado::de(0x0009_0317), Estado::ContextoCaducado);
        assert_eq!(Estado::de(0x0009_0320), Estado::CredencialesIncompletas);
        assert_eq!(Estado::de(0x0009_0999), Estado::Aviso(0x0009_0999));
        assert!(matches!(
            Estado::de(0x8009_0325_u32 as i32),
            Estado::Fallo(_)
        ));
    }

    #[test]
    fn clasifica_los_fallos_de_certificado() {
        let motivo = |c: u32| match error_de(c as i32) {
            ErrorTls::Certificado { motivo, .. } => Some(motivo),
            _ => None,
        };
        assert_eq!(motivo(0x8009_0325), Some(MotivoCertificado::RaizNoFiable));
        assert_eq!(motivo(0x8009_0328), Some(MotivoCertificado::Caducado));
        assert_eq!(motivo(0x8009_0322), Some(MotivoCertificado::NombreDistinto));
        assert_eq!(motivo(0x8009_2010), Some(MotivoCertificado::Revocado));
        assert!(matches!(
            error_de(0x8009_0331_u32 as i32),
            ErrorTls::Negociacion { .. }
        ));
        assert!(matches!(
            error_de(0x8009_9999_u32 as i32),
            ErrorTls::Sistema { .. }
        ));
    }
}
