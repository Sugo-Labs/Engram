//! Errores del entorno del proceso: raíz del proyecto, configuración, `.env`, recursos
//! incrustados y transcripts.
//!
//! Agrupa lo que falla al leer o escribir el entorno local (rutas, ficheros de configuración y
//! datos del disco), con la regla común de guardar el texto de la causa y no el `io::Error`
//! para poder clonarse y compararse en pruebas.

use std::fmt;
use std::path::PathBuf;

/// Fallo al resolver la raíz del proyecto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorRutas {
    /// No se pudo averiguar la ubicación del ejecutable.
    EjecutableDesconocido {
        /// Texto del sistema operativo (solo para mostrar).
        detalle: String,
    },
    /// Desde `inicio` (directorio del ejecutable) no se reconoce ninguna raíz de Engram.
    RaizNoEncontrada {
        /// Directorio desde el que se buscó hacia arriba.
        inicio: PathBuf,
    },
}

impl fmt::Display for ErrorRutas {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorRutas::EjecutableDesconocido { detalle } => {
                write!(f, "no se pudo localizar el ejecutable: {detalle}")
            }
            ErrorRutas::RaizNoEncontrada { inicio } => write!(
                f,
                "no se encontró la raíz de Engram desde {}: el ejecutable no está en la carpeta bin/ de una instalación 5.0 (la que lleva data/engram-raiz.json, que escribe `engram instalar`) ni dentro de un clon del repositorio (package.json de Engram). Usa el ejecutable de bin/ de tu instalación o reinstala Engram",
                inicio.display()
            ),
        }
    }
}

impl std::error::Error for ErrorRutas {}

/// Fallo de configuración.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorConfig {
    /// El `.env` existe pero no se pudo leer.
    Lectura {
        /// Ruta del `.env`.
        ruta: PathBuf,
        /// Texto del sistema operativo (solo para mostrar).
        detalle: String,
    },
}

impl fmt::Display for ErrorConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorConfig::Lectura { ruta, detalle } => {
                write!(f, "no se pudo leer {}: {}", ruta.display(), detalle)
            }
        }
    }
}

impl std::error::Error for ErrorConfig {}

/// Fallo al aplicar un cambio sobre el fichero `.env` (porte de lo que en Node eran excepciones de
/// `fs` en `aplicarEnFichero`). Guarda el texto de la causa, no el `io::Error`, como los demás.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorEscrituraEnv {
    /// El fichero existe pero no se pudo leer.
    Lectura {
        /// Ruta del fichero.
        ruta: PathBuf,
        /// Texto del sistema operativo (solo para mostrar).
        detalle: String,
    },
    /// No se pudo escribir el temporal o renombrarlo sobre el destino.
    Escritura {
        /// Ruta del destino o del temporal.
        ruta: PathBuf,
        /// Texto del sistema operativo (solo para mostrar).
        detalle: String,
    },
}

impl fmt::Display for ErrorEscrituraEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorEscrituraEnv::Lectura { ruta, detalle } => {
                write!(f, "no se pudo leer {}: {detalle}", ruta.display())
            }
            ErrorEscrituraEnv::Escritura { ruta, detalle } => {
                write!(f, "no se pudo escribir {}: {detalle}", ruta.display())
            }
        }
    }
}

impl std::error::Error for ErrorEscrituraEnv {}

/// Fallo al leer un fichero de datos común incrustado en el ejecutable (`recursos/*.json`).
///
/// Por qué existe aunque los datos viajan dentro del binario: se validan al compilar con las
/// pruebas, pero un fichero editado a mano con una forma inesperada debe dar un error con
/// nombre, no un pánico, y el llamador decide si degrada o avisa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorRecursos {
    /// Nombre del fichero de datos (`env-catalog.json`...).
    pub fichero: &'static str,
    /// Causa concreta, en texto.
    pub detalle: String,
}

impl fmt::Display for ErrorRecursos {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "fichero de datos «{}» inválido: {}",
            self.fichero, self.detalle
        )
    }
}

impl std::error::Error for ErrorRecursos {}

/// Fallo del servicio de configuración del `.env` (porte de `ErrorEnv` y de las excepciones de
/// infraestructura de `src/env-service.js`).
///
/// Dos familias porque cada transporte las traduce distinto: la POLÍTICA (clave desconocida,
/// secreto, nivel `motor`, valor inválido) lleva un estado HTTP-like (400 o 403) y un texto ya
/// redactado para el usuario; la INFRAESTRUCTURA (disco ilegible, permisos) es un 500.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorServicioEnv {
    /// Fallo de política: 400 (petición inválida) o 403 (prohibido).
    Politica {
        /// Texto en español de España, para enseñar tal cual.
        mensaje: String,
        /// 400 o 403.
        estado: u16,
    },
    /// Fallo de infraestructura al leer o escribir el `.env`.
    Infraestructura {
        /// Causa, en texto.
        detalle: String,
    },
}

impl fmt::Display for ErrorServicioEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorServicioEnv::Politica { mensaje, .. } => f.write_str(mensaje),
            ErrorServicioEnv::Infraestructura { detalle } => f.write_str(detalle),
        }
    }
}

impl std::error::Error for ErrorServicioEnv {}

/// Fallo al listar los transcripts de un workspace (porte de las excepciones de `fs` de
/// `transcriptsIn` en `src/transcripts.js`). Guarda el texto de la causa, no el `io::Error`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorTranscripts {
    /// Carpeta o fichero sobre el que falló la operación.
    pub ruta: PathBuf,
    /// Causa concreta, en texto.
    pub detalle: String,
}

impl fmt::Display for ErrorTranscripts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "no se pudo leer {}: {}",
            self.ruta.display(),
            self.detalle
        )
    }
}

impl std::error::Error for ErrorTranscripts {}
