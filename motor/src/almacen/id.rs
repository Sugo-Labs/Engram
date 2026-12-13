//! Identificador de memoria: el tipo que impide mezclar un id de fila de `memories` con una marca
//! de tiempo, un contador o el rowid de otra tabla (todos `i64` pelados hasta ahora).
//!
//! Único dueño de la regla «un id de memoria es un entero ≥ 1» (rowid autoincremental de
//! `memories`; el 0 y los negativos no existen). Mismo espacio de ids para toda fila de esa tabla:
//! memorias, pendientes, preferencias, handoff y el `spark_id` de la colmena.
//!
//! Por qué dos constructores: dentro del almacén el id llega de SQLite como `i64`
//! ([`IdMemoria::nuevo`]); en la frontera con las herramientas llega de JSON como `f64`
//! ([`IdMemoria::desde_js`]) y la validación replica `Number.isInteger(id) && id >= 1` de Node,
//! cuyos mensajes de error conserva cada llamador (aquí solo se decide si el valor vale).
//!
//! Un entero ≥ 2^63 es entero para Node (pasa su validación y su búsqueda no encuentra nada) pero
//! no puede ser un rowid: [`IdMemoria::clasificar_js`] lo distingue ([`IdJs::Inexistente`]) para
//! que cada llamador dé el «no existe» de Node y no el «debe ser entero positivo».
//!
//! Puerta pública: [`IdMemoria`], [`IdJs`] y [`IdMemoriaInvalido`].

use std::fmt;

use crate::almacen::modelo::CampoFila;
use crate::almacen::sqlite::{Conexion, Fila, Ligable, NumeroJs, Sentencia};
use crate::compat_js::es_entero_js;
use crate::error::{ErrorAlmacen, ErrorSqlite};
use crate::json::Valor as Json;

/// 2^63 como `f64`: el primer valor que ya no cabe en un `i64`. Un id de JSON por encima no puede
/// existir como rowid, y convertirlo con `as` lo saturaría en silencio a otro id distinto.
const LIMITE_I64: f64 = 9_223_372_036_854_775_808.0;

/// Código de resultado de SQLite `SQLITE_MISMATCH` (20): el tipo del dato no es el de la columna.
/// Es el que mejor describe una celda de id con un valor que el tipo no admite.
const SQLITE_MISMATCH: i32 = 20;

/// Un valor que no es un id de memoria válido (no es un entero ≥ 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdMemoriaInvalido;

impl fmt::Display for IdMemoriaInvalido {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "un id de memoria debe ser un entero positivo")
    }
}

impl std::error::Error for IdMemoriaInvalido {}

impl From<IdMemoriaInvalido> for ErrorAlmacen {
    /// Para el `?` de las costuras donde un id inválido solo puede venir de una base corrupta (p.
    /// ej. el `last_insert_rowid`); las validaciones de entrada ponen su propio mensaje de Node.
    fn from(_: IdMemoriaInvalido) -> Self {
        ErrorAlmacen::regla("id de memoria no válido: se esperaba un entero positivo")
    }
}

/// Un `Number` de Node usado como id, clasificado como lo ve Node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IdJs {
    /// No pasa `Number.isInteger(x) && x >= 1`.
    NoEntero,
    /// Entero ≥ 1 para JavaScript pero sin fila posible (≥ 2^63): Node lo buscaba y no existía.
    Inexistente(f64),
    /// Un id que puede existir.
    Valido(IdMemoria),
}

/// Id de una fila de `memories`. El campo es privado: la única forma de obtener uno es un
/// constructor validado (o leerlo de una celda ya comprobada), así que un `IdMemoria` en la mano
/// garantiza «entero ≥ 1».
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IdMemoria(i64);

impl IdMemoria {
    /// Valida un `i64` (lo que devuelve SQLite o un contador del propio almacén).
    ///
    /// # Errors
    /// [`IdMemoriaInvalido`] si `valor < 1`.
    pub fn nuevo(valor: i64) -> Result<Self, IdMemoriaInvalido> {
        if valor >= 1 {
            Ok(IdMemoria(valor))
        } else {
            Err(IdMemoriaInvalido)
        }
    }

    /// Valida un número de JSON como lo hace Node: `Number.isInteger(id) && id >= 1`.
    ///
    /// Un valor ≥ 2^63 (entero para JavaScript, pero imposible como rowid) también se rechaza:
    /// no existe fila con ese id y `as i64` lo habría saturado a `i64::MAX`.
    ///
    /// # Errors
    /// [`IdMemoriaInvalido`] si no es un entero finito en `[1, 2^63)`.
    pub fn desde_js(valor: f64) -> Result<Self, IdMemoriaInvalido> {
        if es_entero_js(valor) && (1.0..LIMITE_I64).contains(&valor) {
            // Entero ya comprobado y dentro de rango: la conversión es exacta.
            Ok(IdMemoria(valor as i64))
        } else {
            Err(IdMemoriaInvalido)
        }
    }

    /// Clasifica un número de JSON como lo ve Node (ver [`IdJs`]).
    pub fn clasificar_js(valor: f64) -> IdJs {
        if !(es_entero_js(valor) && valor >= 1.0) {
            return IdJs::NoEntero;
        }
        IdMemoria::desde_js(valor).map_or(IdJs::Inexistente(valor), IdJs::Valido)
    }

    /// El id de la fila que `conexion` acaba de insertar en `memories` (`last_insert_rowid`).
    ///
    /// Único punto donde un rowid recién creado se convierte en id de memoria: todas las altas
    /// (memoria, preferencia, pendiente, handoff) lo piden aquí en vez de validar cada una.
    ///
    /// # Errors
    /// [`ErrorAlmacen`] si SQLite devuelve un rowid < 1 (no hubo inserción en esta conexión).
    pub(crate) fn ultimo_insertado(conexion: &Conexion) -> Result<Self, ErrorAlmacen> {
        Ok(IdMemoria::nuevo(conexion.ultimo_id())?)
    }

    /// El valor numérico, para las costuras con SQL, aritmética de rangos o texto.
    pub fn valor(self) -> i64 {
        self.0
    }

    /// Como número JSON (`Number` de Node: un `f64`).
    pub fn a_json(self) -> Json {
        Json::Numero(self.0 as f64)
    }
}

impl fmt::Display for IdMemoria {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<IdMemoria> for NumeroJs {
    /// Donde Node ligaba el id como `Number` (REAL), el almacén lo sigue ligando así: es lo que
    /// comparan las pruebas diferenciales de las filas escritas. Donde no hay esa razón se liga
    /// el `IdMemoria` directamente, como entero.
    fn from(id: IdMemoria) -> Self {
        NumeroJs(id.0 as f64)
    }
}

impl Ligable for IdMemoria {
    fn ligar(&self, s: &mut Sentencia<'_>, i: i32) -> Result<(), ErrorSqlite> {
        s.ligar_entero(i, self.0)
    }
}

impl CampoFila for IdMemoria {
    /// Una celda con un id < 1 es una base corrupta o ajena: error del almacén, nunca pánico.
    fn leer(f: &Fila<'_>, i: usize) -> Result<Self, ErrorSqlite> {
        let v = f.entero(i)?;
        IdMemoria::nuevo(v).map_err(|_| ErrorSqlite {
            codigo: SQLITE_MISMATCH,
            mensaje: format!("la columna {i} guarda {v}, que no es un id de memoria (entero >= 1)"),
            sentencia: None,
        })
    }

    fn a_json(&self) -> Json {
        IdMemoria::a_json(*self)
    }
}

/// Atajo de las pruebas para escribir un id literal (`idm(3)`): un valor inválido es un error de
/// la propia prueba, así que aquí sí se permite el pánico.
#[cfg(test)]
pub(crate) fn idm(valor: i64) -> IdMemoria {
    IdMemoria::nuevo(valor).expect("id de prueba >= 1")
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn nuevo_exige_uno_o_mas() {
        assert_eq!(IdMemoria::nuevo(1).map(IdMemoria::valor), Ok(1));
        assert_eq!(
            IdMemoria::nuevo(i64::MAX).map(IdMemoria::valor),
            Ok(i64::MAX)
        );
        assert_eq!(IdMemoria::nuevo(0), Err(IdMemoriaInvalido));
        assert_eq!(IdMemoria::nuevo(-1), Err(IdMemoriaInvalido));
    }

    #[test]
    fn desde_js_replica_number_is_integer_y_cota() {
        assert_eq!(IdMemoria::desde_js(1.0).map(IdMemoria::valor), Ok(1));
        assert_eq!(
            IdMemoria::desde_js(9_007_199_254_740_992.0).map(IdMemoria::valor),
            Ok(9_007_199_254_740_992)
        );
        for malo in [
            0.0,
            -0.0,
            -1.0,
            1.5,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            // 2^63: entero en JavaScript pero sin rowid posible.
            9_223_372_036_854_775_808.0,
            1e300,
        ] {
            assert_eq!(IdMemoria::desde_js(malo), Err(IdMemoriaInvalido), "{malo}");
        }
    }

    #[test]
    fn salidas_json_y_texto() {
        let id = IdMemoria::nuevo(42).unwrap();
        assert_eq!(id.a_json(), Json::Numero(42.0));
        assert_eq!(id.to_string(), "42");
    }

    #[test]
    fn el_orden_es_el_numerico() {
        let (a, b) = (IdMemoria::nuevo(2).unwrap(), IdMemoria::nuevo(10).unwrap());
        assert!(a < b);
    }
}
