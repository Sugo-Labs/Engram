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
    /// El corpus de origen no se pudo copiar (disco, permisos, base ocupada). El origen no se ha
    /// tocado y repetir el relevo puede completarlo.
    Base {
        /// Causa, en texto.
        detalle: String,
    },
    /// El corpus de origen no vale: dañado, ajeno, de un esquema futuro, o su copia no reproduce sus
    /// tablas. El origen no se ha tocado y repetir el relevo NO lo arregla.
    OrigenInvalido {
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
            Self::OrigenInvalido { detalle } => write!(
                f,
                "el corpus de Node no ha pasado la comprobación de la copia: {detalle}"
            ),
            Self::Destino { motivo } => f.write_str(motivo),
        }
    }
}

impl std::error::Error for ErrorRelevo {}
