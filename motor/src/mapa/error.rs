//! El error de la puerta del mapa.

use std::fmt;

use crate::error::ErrorAlmacen;
use crate::mapa::colocacion::{AjusteInvalido, GrafoInvalido};

/// Por qué no se pudo servir el mapa. Ninguna variante es una entrada del usuario mal formada:
/// son fallos del almacén o invariantes internas que no deberían romperse.
#[derive(Debug)]
pub enum ErrorMapa {
    /// Falló la lectura o la escritura en el almacén.
    Almacen(ErrorAlmacen),
    /// El grafo leído no cumple las invariantes de la colocación.
    Grafo(GrafoInvalido),
    /// Los ajustes de colocación están fuera de rango.
    Ajustes(AjusteInvalido),
}

impl fmt::Display for ErrorMapa {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // El texto que ya enseña el panel para un fallo del almacén, no el `Debug` de SQLite.
            ErrorMapa::Almacen(e) => f.write_str(&e.mensaje_cliente()),
            ErrorMapa::Grafo(e) => write!(f, "mapa: {e}"),
            ErrorMapa::Ajustes(e) => write!(f, "mapa: {e}"),
        }
    }
}

impl std::error::Error for ErrorMapa {}

impl From<ErrorAlmacen> for ErrorMapa {
    fn from(e: ErrorAlmacen) -> Self {
        ErrorMapa::Almacen(e)
    }
}

impl From<GrafoInvalido> for ErrorMapa {
    fn from(e: GrafoInvalido) -> Self {
        ErrorMapa::Grafo(e)
    }
}

impl From<AjusteInvalido> for ErrorMapa {
    fn from(e: AjusteInvalido) -> Self {
        ErrorMapa::Ajustes(e)
    }
}
