//! Errores tipados del instalador.
//!
//! Dos familias con tratamiento distinto en el flujo:
//! - **Detienen UNA acción** ([`ErrorInstalador::JsonIlegible`], [`ErrorInstalador::Estructura`],
//!   [`ErrorInstalador::Io`], [`ErrorInstalador::Externo`], [`ErrorInstalador::Manual`]): el fichero afectado queda intacto, se cuenta el error y el resto del
//!   plan sigue. Por qué: el instalador de Node regeneraba desde `{}` un `settings.json` que no se
//!   podía leer (comentarios, comas finales) y borraba los ajustes del usuario; aquí NUNCA se
//!   escribe sobre algo que no se ha entendido.
//! - **Abortan el plan** ([`ErrorInstalador::Genoma`], [`ErrorInstalador::Recursos`],
//!   [`ErrorInstalador::Ejecutable`], [`ErrorInstalador::Entorno`]): sin ellos no hay plan fiable
//!   (sin genoma no se puede generar el bloque de reglas; sin ejecutable propio no se puede cablear
//!   ningún hook hacia él).

use crate::adn::ErrorAdn;
use crate::error::ErrorRecursos;
use std::fmt;

/// Error del instalador.
#[derive(Debug)]
pub enum ErrorInstalador {
    /// Un fichero JSON existe pero no se puede interpretar (comentarios, comas finales,
    /// contenido corrupto o codificación inválida).
    JsonIlegible {
        /// Ruta del fichero.
        ruta: String,
        /// Causa concreta.
        motivo: String,
    },
    /// El JSON se lee, pero su forma no permite fusionar con seguridad (la raíz no es un objeto,
    /// `hooks` no es un objeto...).
    Estructura {
        /// Ruta del fichero.
        ruta: String,
        /// Qué no es como se esperaba.
        detalle: String,
    },
    /// Fallo de entrada/salida sobre una ruta concreta.
    Io {
        /// Ruta afectada.
        ruta: String,
        /// Causa del sistema operativo.
        causa: std::io::Error,
    },
    /// El genoma (`recursos/adn.json`) no se pudo cargar.
    Genoma(ErrorAdn),
    /// Un fichero de datos incrustado (catálogo, marcadores) es inválido.
    Recursos(ErrorRecursos),
    /// Este ejecutable no se puede copiar o verificar en `<raíz>/bin/`.
    Ejecutable(String),
    /// El entorno del proceso no permite instalar (sin directorio personal, sin raíz...).
    Entorno(String),
    /// Algo ajeno al instalador (el programa `claude`, el supervisor de arranque, un demonio que no
    /// para) no hizo lo pedido: el texto dice qué hacer a mano. Detiene UNA acción.
    Externo(String),
    /// Un demonio sigue (o vuelve a estar) vivo cuando ya no debería: un cliente lo relanzó tras
    /// pararlo. Detiene el PLAN (no se borra nada con él vivo) y la orden sale con el código 3.
    DemonioVivo(String),
    /// La acción no se aplica sola y repetir la orden tal cual no lo arreglaría: el texto dice por
    /// qué y qué hacer a mano. Detiene UNA acción. Existe para que un paso que el plan prometió
    /// («reparable») y que no pudo cambiar nada no se cierre con un ✅ ni con «repite la orden».
    Manual(String),
}

impl ErrorInstalador {
    /// Atajo para envolver un error de `std::io` con la ruta afectada.
    pub fn io(ruta: impl Into<String>, causa: std::io::Error) -> Self {
        Self::Io {
            ruta: ruta.into(),
            causa,
        }
    }
}

impl fmt::Display for ErrorInstalador {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::JsonIlegible { ruta, motivo } => write!(
                f,
                "No se puede leer {ruta} como JSON ({motivo}). No se ha modificado: corrígelo a mano \
                 (los comentarios y las comas finales no son JSON válido) y vuelve a ejecutar el instalador."
            ),
            Self::Estructura { ruta, detalle } => write!(
                f,
                "{ruta} tiene una estructura inesperada ({detalle}). No se ha modificado: revísalo a \
                 mano y vuelve a ejecutar el instalador."
            ),
            Self::Io { ruta, causa } => write!(f, "Error de entrada/salida en {ruta}: {causa}"),
            Self::Genoma(e) => write!(f, "{e}"),
            Self::Recursos(e) => write!(f, "{e}"),
            Self::Ejecutable(m) => write!(f, "{m}"),
            Self::Entorno(m) | Self::Externo(m) | Self::DemonioVivo(m) | Self::Manual(m) => {
                write!(f, "{m}")
            }
        }
    }
}

impl std::error::Error for ErrorInstalador {}

impl From<ErrorAdn> for ErrorInstalador {
    fn from(e: ErrorAdn) -> Self {
        Self::Genoma(e)
    }
}

impl From<ErrorRecursos> for ErrorInstalador {
    fn from(e: ErrorRecursos) -> Self {
        Self::Recursos(e)
    }
}
