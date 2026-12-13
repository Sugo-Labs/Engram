//! Lectura ESTRICTA de objetos JSON del actualizador: dueño único de las reglas comunes a todo
//! fichero del actualizador que viene de fuera o de disco (el manifiesto de una release, el diario
//! de la sustitución): un objeto con EXACTAMENTE los campos esperados, texto donde se pide texto,
//! enteros sin signo exactos dentro de su rango y versiones en forma canónica.
//!
//! Por qué un solo dueño: si el manifiesto aceptara un entero «casi exacto» y el diario no (o al
//! revés), la misma regla tendría dos respuestas según el fichero. Cada lector conserva sus
//! propios errores (el manifiesto los publica con sus nombres): convierte [`ErrorCampo`] a los
//! suyos con un `From`.
//!
//! Puerta pública: [`ErrorCampo`]; dentro del actualizador, las funciones de lectura.

use super::version::{ErrorVersion, Version};
use crate::json::{Objeto, Valor};
use std::fmt;

/// Máximo de caracteres de un texto ajeno que se copia a un error: el texto viene de la red o de
/// un fichero manipulado y un mensaje no debe arrastrarlo entero. Rige también para
/// [`super::version::ErrorVersion`].
pub(crate) const MAX_TEXTO_EN_ERROR: usize = 64;

/// Entero más grande que un `f64` (el número de JSON) representa sin pérdida: 2^53 - 1.
// Deriva del dueño único (`compat_js`): el cast es exacto porque el valor cabe en 53 bits.
pub(crate) const MAX_ENTERO_EXACTO: u64 = crate::compat_js::ENTERO_SEGURO_JS as u64;

/// Por qué un campo de un objeto JSON no cumple su forma. `campo` es la ruta legible del campo
/// (`activos[2].bytes`, `operacion.anterior`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorCampo {
    /// El valor no es un objeto.
    NoEsObjeto {
        /// Qué elemento se esperaba objeto.
        donde: String,
    },
    /// Falta un campo obligatorio.
    Ausente {
        /// Ruta del campo.
        campo: String,
    },
    /// Hay un campo que el formato no define.
    Desconocido {
        /// Nombre del campo, recortado.
        campo: String,
    },
    /// El campo existe pero no tiene el tipo JSON esperado.
    TipoErroneo {
        /// Ruta del campo.
        campo: String,
    },
    /// Un número que no es entero, es negativo o no cabe en su rango.
    FueraDeRango {
        /// Ruta del campo.
        campo: String,
    },
    /// El texto no es una versión válida.
    Version {
        /// Ruta del campo.
        campo: String,
        /// Causa.
        causa: ErrorVersion,
    },
    /// La versión es válida pero no está en forma canónica (lleva `v`).
    VersionNoCanonica {
        /// Ruta del campo.
        campo: String,
        /// El texto recibido, recortado.
        texto: String,
    },
}

impl fmt::Display for ErrorCampo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoEsObjeto { donde } => write!(f, "{donde} no es un objeto JSON"),
            Self::Ausente { campo } => write!(f, "falta el campo «{campo}»"),
            Self::Desconocido { campo } => write!(f, "campo desconocido «{campo}»"),
            Self::TipoErroneo { campo } => write!(f, "el campo «{campo}» tiene un tipo erróneo"),
            Self::FueraDeRango { campo } => {
                write!(f, "el campo «{campo}» no es un entero en su rango")
            }
            Self::Version { campo, causa } => write!(f, "«{campo}»: {causa}"),
            Self::VersionNoCanonica { campo, texto } => write!(
                f,
                "«{campo}»: la versión «{texto}» debe escribirse sin «v» (X.Y.Z)"
            ),
        }
    }
}

impl std::error::Error for ErrorCampo {}

/// Recorta un texto ajeno a [`MAX_TEXTO_EN_ERROR`] caracteres.
pub(crate) fn recortar(texto: &str) -> String {
    texto.chars().take(MAX_TEXTO_EN_ERROR).collect()
}

/// El objeto con exactamente los campos `esperados`. `prefijo` antecede al nombre de un campo
/// ausente en el error (`""` en la raíz, `"activos[0]."` dentro de una lista). Lo desconocido se
/// comprueba primero: es lo que delataría un formato de otra versión o un intento de colar datos.
pub(crate) fn objeto_exacto<'a>(
    valor: &'a Valor,
    donde: &str,
    prefijo: &str,
    esperados: &[&str],
) -> Result<&'a Objeto, ErrorCampo> {
    let o = valor.como_objeto().ok_or_else(|| ErrorCampo::NoEsObjeto {
        donde: donde.to_string(),
    })?;
    if let Some((nombre, _)) = o.iter().find(|(k, _)| !esperados.contains(k)) {
        return Err(ErrorCampo::Desconocido {
            campo: recortar(nombre),
        });
    }
    if let Some(falta) = esperados.iter().find(|k| o.obtener(k).is_none()) {
        return Err(ErrorCampo::Ausente {
            campo: format!("{prefijo}{falta}"),
        });
    }
    Ok(o)
}

/// El valor del campo `nombre`; `ruta` es cómo se llama en el error.
pub(crate) fn campo<'a>(o: &'a Objeto, nombre: &str, ruta: &str) -> Result<&'a Valor, ErrorCampo> {
    o.obtener(nombre).ok_or_else(|| ErrorCampo::Ausente {
        campo: ruta.to_string(),
    })
}

/// Error de tipo para el campo `ruta`.
pub(crate) fn tipo_erroneo(ruta: &str) -> ErrorCampo {
    ErrorCampo::TipoErroneo {
        campo: ruta.to_string(),
    }
}

/// Texto del campo `nombre`.
pub(crate) fn texto<'a>(o: &'a Objeto, nombre: &str, ruta: &str) -> Result<&'a str, ErrorCampo> {
    campo(o, nombre, ruta)?
        .como_texto()
        .ok_or_else(|| tipo_erroneo(ruta))
}

/// Lista del campo `nombre`.
pub(crate) fn lista<'a>(
    o: &'a Objeto,
    nombre: &str,
    ruta: &str,
) -> Result<&'a [Valor], ErrorCampo> {
    campo(o, nombre, ruta)?
        .como_lista()
        .ok_or_else(|| tipo_erroneo(ruta))
}

/// Entero sin signo de `0..=max` (`max` se recorta a [`MAX_ENTERO_EXACTO`]: el `f64` de JSON
/// solo representa exactos hasta ahí).
pub(crate) fn entero(o: &Objeto, nombre: &str, ruta: &str, max: u64) -> Result<u64, ErrorCampo> {
    entero_de(campo(o, nombre, ruta)?, ruta, max)
}

/// [`entero`] sobre un valor ya extraído (el elemento de una lista, un campo anulable).
pub(crate) fn entero_de(valor: &Valor, ruta: &str, max: u64) -> Result<u64, ErrorCampo> {
    let n = valor.como_numero().ok_or_else(|| tipo_erroneo(ruta))?;
    let tope = max.min(MAX_ENTERO_EXACTO) as f64;
    if n.is_finite() && n.fract() == 0.0 && (0.0..=tope).contains(&n) {
        Ok(n as u64)
    } else {
        Err(ErrorCampo::FueraDeRango {
            campo: ruta.to_string(),
        })
    }
}

/// Versión en forma canónica `X.Y.Z` (sin `v`): una sola forma de escribir cada versión en lo
/// que se guarda o se firma, para que comparar por texto y por valor den lo mismo.
pub(crate) fn version_canonica(texto: &str, ruta: &str) -> Result<Version, ErrorCampo> {
    let v = Version::leer(texto).map_err(|causa| ErrorCampo::Version {
        campo: ruta.to_string(),
        causa,
    })?;
    if v.to_string() == texto {
        Ok(v)
    } else {
        Err(ErrorCampo::VersionNoCanonica {
            campo: ruta.to_string(),
            texto: recortar(texto),
        })
    }
}
