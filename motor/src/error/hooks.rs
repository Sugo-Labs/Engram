//! Errores de los hooks de cliente y del motor de expresiones regulares que usan sus filtros.
//!
//! Familia propia porque un hook jamás debe romper al cliente: el despachador decide por la
//! variante, y el motor de regex es lo único que sus filtros de herramientas pueden dar mal.

use std::fmt;

use super::entorno::ErrorRutas;
use std::path::PathBuf;

/// Fallo del motor de expresiones regulares.
///
/// Por qué cuatro variantes y no un texto libre: el llamador (p. ej. el filtro de
/// herramientas de los taps) debe poder distinguir un patrón que Node tampoco
/// aceptaría (`Sintaxis`) de uno válido en JavaScript que este motor se niega a
/// ejecutar (`NoSoportado`), porque ante lo segundo la única conducta honesta es
/// avisar: un resultado silenciosamente distinto del de Node sería peor que un error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorRegex {
    /// El patrón o las banderas son inválidos también en JavaScript.
    /// `posicion` cuenta caracteres del patrón (o de las banderas) desde 0.
    Sintaxis {
        /// Posición en caracteres desde 0.
        posicion: usize,
        /// Descripción del fallo de sintaxis.
        detalle: String,
    },
    /// Sintaxis válida en JavaScript que el motor no implementa a propósito
    /// (retro-referencias, `\p{}`, banderas `s u y d v`, grupos con nombre...).
    NoSoportado {
        /// Posición en caracteres desde 0.
        posicion: usize,
        /// Qué construcción no está implementada.
        detalle: String,
    },
    /// La búsqueda agotó su presupuesto de pasos: freno contra el bloqueo
    /// catastrófico por vuelta atrás (`(a+)+$` sobre un texto largo).
    LimitePasos {
        /// Pasos que se permitían.
        limite: u64,
    },
    /// El desplazamiento de inicio cae fuera del texto o en mitad de un carácter UTF-8.
    PosicionInvalida {
        /// Desplazamiento pedido, en bytes.
        posicion: usize,
    },
}

impl fmt::Display for ErrorRegex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorRegex::Sintaxis { posicion, detalle } => {
                write!(
                    f,
                    "expresión regular inválida en la posición {posicion}: {detalle}"
                )
            }
            ErrorRegex::NoSoportado { posicion, detalle } => write!(
                f,
                "expresión regular no soportada por el motor en la posición {posicion}: {detalle}"
            ),
            ErrorRegex::LimitePasos { limite } => write!(
                f,
                "la búsqueda superó el límite de {limite} pasos (posible bloqueo catastrófico)"
            ),
            ErrorRegex::PosicionInvalida { posicion } => write!(
                f,
                "la posición {posicion} no es un límite de carácter dentro del texto"
            ),
        }
    }
}

impl std::error::Error for ErrorRegex {}

/// Fallo interno de un hook.
///
/// Por qué tipado: un hook jamás debe romper al cliente, así que el despachador
/// decide por la variante qué hacer (callar y salir con 0, o con 1 si el nombre no
/// existe) y el texto humano solo viaja a stderr. Nunca reproduce los mensajes de V8
/// (decisión D-5 de `MIGRACION.md`): cada caso lleva un mensaje propio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorHook {
    /// No existe un hook con ese nombre.
    Desconocido(String),
    /// No se pudo deducir la raíz de instalación (de ella cuelgan `.env` y el genoma).
    Rutas(ErrorRutas),
    /// El genoma (`recursos/adn.json`) falta, es ilegible o tiene otra forma.
    Genoma {
        /// Ruta del fichero de datos.
        ruta: PathBuf,
        /// Causa concreta, en texto.
        detalle: String,
    },
    /// La entrada es el valor JSON `null` y el hook necesita leer un campo de ella
    /// (Node lanzaba un `TypeError` de V8 aquí).
    EntradaNula {
        /// Campo que se intentaba leer.
        campo: &'static str,
    },
}

impl fmt::Display for ErrorHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorHook::Desconocido(nombre) => write!(f, "hook desconocido: {nombre}"),
            ErrorHook::Rutas(e) => write!(f, "no se pudo deducir la raíz de instalación: {e}"),
            ErrorHook::Genoma { ruta, detalle } => write!(
                f,
                "no se pudo cargar el genoma ADN desde {}: {detalle}",
                ruta.display()
            ),
            ErrorHook::EntradaNula { campo } => {
                write!(f, "la entrada es null y no tiene el campo `{campo}`")
            }
        }
    }
}

impl std::error::Error for ErrorHook {}
