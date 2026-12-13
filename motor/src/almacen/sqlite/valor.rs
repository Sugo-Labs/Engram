//! Valores de SQLite y su ligadura a parámetros. Sin `unsafe`: las llamadas a C viven en
//! `sentencia.rs`, aquí solo se decide QUÉ tipo SQL recibe cada tipo de Rust.
//!
//! Puerta pública: [`Valor`] (celda dinámica), [`ValorSql`] (argumento de una función de
//! usuario), [`Ligable`] (lo que se puede pasar como parámetro) y [`NumeroJs`].
#![forbid(unsafe_code)]

use super::Sentencia;
use crate::error::ErrorSqlite;

/// Celda de SQLite con su tipo dinámico. Es lo que devuelven `Fila::valor` (huellas y
/// volcados, donde el tipo importa) y lo que devuelve una función de usuario.
#[derive(Debug, Clone, PartialEq)]
pub enum Valor {
    /// `NULL`.
    Nulo,
    /// Entero de 64 bits.
    Entero(i64),
    /// Real de 64 bits.
    Real(f64),
    /// Texto UTF-8.
    Texto(String),
    /// Blob.
    Bytes(Vec<u8>),
}

/// Argumento que recibe una función de usuario. Sin BLOB a propósito: ninguna función del
/// almacén los recibe y cada variante nueva alarga el `unsafe` de `funcion.rs`; si un día
/// hace falta se añade allí con su `sqlite3_value_blob`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ValorSql<'a> {
    /// `NULL`.
    Nulo,
    /// Entero de 64 bits.
    Entero(i64),
    /// Real de 64 bits.
    Real(f64),
    /// Texto UTF-8 prestado.
    Texto(&'a str),
}

/// Un número tal y como lo liga better-sqlite3 desde JavaScript: SIEMPRE como `REAL`
/// (`sqlite3_bind_double`), también si es entero.
///
/// Causa raíz de que exista (paridad con Node, especificación §3.8): en una columna la
/// afinidad convierte un `REAL` entero en entero, pero en una expresión sin columna el tipo
/// manda (`? / 1000` divide en real con un `REAL` y en entero con un `INTEGER`; en una columna
/// de texto un `REAL` se guarda como `'5.0'`). Donde Node liga un `Number`, Rust liga
/// `NumeroJs`; solo lo que Node ligaba como `BigInt` (o no existía) usa `i64`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NumeroJs(pub f64);

impl From<f64> for NumeroJs {
    fn from(v: f64) -> Self {
        NumeroJs(v)
    }
}

impl From<i64> for NumeroJs {
    /// Como en JavaScript, por encima de 2^53 se pierde precisión: es la paridad buscada.
    fn from(v: i64) -> Self {
        NumeroJs(v as f64)
    }
}

impl From<i32> for NumeroJs {
    fn from(v: i32) -> Self {
        NumeroJs(f64::from(v))
    }
}

impl From<u32> for NumeroJs {
    fn from(v: u32) -> Self {
        NumeroJs(f64::from(v))
    }
}

impl From<usize> for NumeroJs {
    fn from(v: usize) -> Self {
        NumeroJs(v as f64)
    }
}

/// El `NULL` de SQL como parámetro.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nulo;

/// Cualquier cosa que se pueda ligar a un parámetro `?N`. Los parámetros viajan como
/// `&[&dyn Ligable]`; para un texto se pasa `&"texto"` (un `&&str`) y para un `Option<T>`,
/// `None` liga `NULL`.
pub trait Ligable {
    /// Liga el valor al parámetro `i` (empieza en 1, como en SQLite).
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si `i` está fuera del rango de parámetros o el valor no cabe en SQLite.
    fn ligar(&self, s: &mut Sentencia<'_>, i: i32) -> Result<(), ErrorSqlite>;
}

impl Ligable for NumeroJs {
    fn ligar(&self, s: &mut Sentencia<'_>, i: i32) -> Result<(), ErrorSqlite> {
        s.ligar_real(i, self.0)
    }
}

impl Ligable for i64 {
    fn ligar(&self, s: &mut Sentencia<'_>, i: i32) -> Result<(), ErrorSqlite> {
        s.ligar_entero(i, *self)
    }
}

impl Ligable for f64 {
    fn ligar(&self, s: &mut Sentencia<'_>, i: i32) -> Result<(), ErrorSqlite> {
        s.ligar_real(i, *self)
    }
}

impl Ligable for &str {
    fn ligar(&self, s: &mut Sentencia<'_>, i: i32) -> Result<(), ErrorSqlite> {
        s.ligar_texto(i, self)
    }
}

impl Ligable for String {
    fn ligar(&self, s: &mut Sentencia<'_>, i: i32) -> Result<(), ErrorSqlite> {
        s.ligar_texto(i, self)
    }
}

impl Ligable for &[u8] {
    fn ligar(&self, s: &mut Sentencia<'_>, i: i32) -> Result<(), ErrorSqlite> {
        s.ligar_bytes(i, self)
    }
}

impl Ligable for Vec<u8> {
    fn ligar(&self, s: &mut Sentencia<'_>, i: i32) -> Result<(), ErrorSqlite> {
        s.ligar_bytes(i, self)
    }
}

impl Ligable for Nulo {
    fn ligar(&self, s: &mut Sentencia<'_>, i: i32) -> Result<(), ErrorSqlite> {
        s.ligar_nulo(i)
    }
}

impl<T: Ligable> Ligable for Option<T> {
    fn ligar(&self, s: &mut Sentencia<'_>, i: i32) -> Result<(), ErrorSqlite> {
        match self {
            Some(v) => v.ligar(s, i),
            None => s.ligar_nulo(i),
        }
    }
}

impl Ligable for Valor {
    fn ligar(&self, s: &mut Sentencia<'_>, i: i32) -> Result<(), ErrorSqlite> {
        match self {
            Valor::Nulo => s.ligar_nulo(i),
            Valor::Entero(v) => s.ligar_entero(i, *v),
            Valor::Real(v) => s.ligar_real(i, *v),
            Valor::Texto(v) => s.ligar_texto(i, v),
            Valor::Bytes(v) => s.ligar_bytes(i, v),
        }
    }
}
