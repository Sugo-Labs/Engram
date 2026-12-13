//! Errores del relevo. Un tipo para el módulo (como `instalador::error`): lo que falla en un paso
//! viaja con su causa, y el flujo decide el código de salida.
//!
//! Puerta pública: [`ErrorRelevo`].

use std::fmt;

/// Fallo de un paso del relevo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorRelevo {
    /// Fallo de entrada/salida sobre `ruta`.
    Io {
        /// Qué se intentaba.
        operacion: String,
        /// Ruta afectada.
        ruta: String,
        /// Causa, en texto.
        detalle: String,
    },
    /// El corpus de origen no se pudo copiar o verificar. El origen no se ha tocado.
    Base {
        /// Causa, en texto.
        detalle: String,
    },
    /// El destino no admite la instalación o es incompatible con el origen.
    Destino {
        /// Motivo, en texto.
        motivo: String,
    },
}

impl ErrorRelevo {
    /// Error de E/S con su contexto.
    pub fn io(operacion: &str, ruta: &std::path::Path, e: &std::io::Error) -> Self {
        Self::Io {
            operacion: operacion.to_string(),
            ruta: ruta.display().to_string(),
            detalle: e.to_string(),
        }
    }
}

impl fmt::Display for ErrorRelevo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io {
                operacion,
                ruta,
                detalle,
            } => write!(f, "{operacion} {ruta}: {detalle}"),
            Self::Base { detalle } => write!(f, "no se pudo copiar el corpus de Node: {detalle}"),
            Self::Destino { motivo } => f.write_str(motivo),
        }
    }
}

impl std::error::Error for ErrorRelevo {}
