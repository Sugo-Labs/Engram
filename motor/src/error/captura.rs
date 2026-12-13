//! Errores de las operaciones de memoria sobre la entrada del usuario: captura, opciones de
//! recall, recall y listado.
//!
//! Familia propia porque su `Display` es EL texto de Node, que llega tal cual al cliente (MCP
//! o REST): no se reescribe sin cambiar el contrato observable.

use std::fmt;

use super::almacen::ErrorAlmacen;
use super::modelos::ErrorEmbeddings;

/// Entrada inválida al capturar o consultar una memoria (porte de los `throw` de
/// `src/validators.js`). El texto de `Display` es EL de Node, en español, porque llega tal cual
/// al cliente (en MCP como respuesta de error, en REST como `{error}`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorCaptura {
    /// Se esperaba un entero mayor o igual que 1.
    EnteroNoPositivo {
        /// Etiqueta del parámetro, para el mensaje.
        nombre: String,
    },
    /// Se esperaba una cadena con contenido (no vacía ni solo espacios).
    TextoObligatorio {
        /// Etiqueta del parámetro, para el mensaje.
        nombre: String,
    },
}

impl fmt::Display for ErrorCaptura {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorCaptura::EnteroNoPositivo { nombre } => {
                write!(f, "{nombre} debe ser un entero positivo")
            }
            ErrorCaptura::TextoObligatorio { nombre } => {
                write!(f, "{nombre} es obligatorio (string)")
            }
        }
    }
}

impl std::error::Error for ErrorCaptura {}

/// Opción de `recall` inválida (porte de los `TypeError`, `RangeError` y `Error` que lanzan
/// `src/adaptive-floor.js` y `src/effort.js`). El texto de `Display` es EL de Node: nunca se
/// degrada en silencio un valor fuera de rango a un recall vacío misterioso, y el cliente ve el
/// mensaje tal cual.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorOpcionRecall {
    /// La opción no tiene la forma esperada (`TypeError` en Node).
    Tipo(String),
    /// Valor fuera de rango (`RangeError` en Node).
    Rango(String),
    /// Valor fuera de una lista cerrada (`effort`, `order_by`; `Error` en Node).
    Desconocida(String),
}

impl fmt::Display for ErrorOpcionRecall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorOpcionRecall::Tipo(m)
            | ErrorOpcionRecall::Rango(m)
            | ErrorOpcionRecall::Desconocida(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for ErrorOpcionRecall {}

/// Fallo de un recall (`recall::recuperar`). Las degradaciones que Node tragaba no son errores: van
/// contadas en los avisos de la respuesta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorRecall {
    /// Una opción no es válida (se comprueba antes de embeber ni leer nada).
    Opcion(ErrorOpcionRecall),
    /// El embebedor no pudo dar el vector de la consulta.
    Consulta(ErrorEmbeddings),
    /// Fallo del almacén (también la consulta de dimensión distinta, con el mensaje de Node).
    Almacen(ErrorAlmacen),
}

impl fmt::Display for ErrorRecall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorRecall::Opcion(e) => write!(f, "{e}"),
            ErrorRecall::Consulta(e) => write!(f, "{e}"),
            ErrorRecall::Almacen(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ErrorRecall {}

impl From<ErrorOpcionRecall> for ErrorRecall {
    fn from(e: ErrorOpcionRecall) -> Self {
        ErrorRecall::Opcion(e)
    }
}

impl From<ErrorEmbeddings> for ErrorRecall {
    fn from(e: ErrorEmbeddings) -> Self {
        ErrorRecall::Consulta(e)
    }
}

impl From<ErrorAlmacen> for ErrorRecall {
    fn from(e: ErrorAlmacen) -> Self {
        ErrorRecall::Almacen(e)
    }
}

/// Fallo del listado de memorias: al proyectar una fila (porte del `RangeError: Invalid time
/// value` que lanza `new Date(x).toISOString()` en `src/list-memories.js`) o al leer sus filtros
/// de los argumentos JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorListado {
    /// Un campo de fecha de una fila no es un instante válido (falta, no es numérico o cae fuera
    /// del rango de `Date`).
    FechaInvalida {
        /// Nombre del campo (`created_at`, `updated_at` o `superseded_at`).
        campo: &'static str,
    },
    /// Un filtro de texto (`sector`, `topic`...) verdadero para JavaScript pero que no es texto
    /// (divergencia DH-1: Node lo ligaba tal cual y `better-sqlite3` reventaba o casaba a medias).
    FiltroNoEsTexto {
        /// Nombre del filtro.
        campo: &'static str,
    },
    /// `limit` u `offset` presente pero que no es un número ni `null` (DH-1).
    FiltroNoEsNumero {
        /// Nombre del filtro.
        campo: &'static str,
    },
}

impl fmt::Display for ErrorListado {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        use crate::herramientas::argumentos::{debe_ser_numero, debe_ser_texto};
        match self {
            ErrorListado::FechaInvalida { campo } => {
                write!(f, "Invalid time value (campo {campo})")
            }
            // El texto de DH-1 tiene un solo dueño: el de los argumentos de las herramientas.
            ErrorListado::FiltroNoEsTexto { campo } => f.write_str(&debe_ser_texto(campo)),
            ErrorListado::FiltroNoEsNumero { campo } => f.write_str(&debe_ser_numero(campo)),
        }
    }
}

impl std::error::Error for ErrorListado {}
