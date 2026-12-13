//! Sentencia preparada: ligar parámetros, avanzar y leer columnas.
//!
//! Dos tipos con una frontera clara: [`Sentencia`] es la sentencia con su ciclo de vida
//! (preparada por la caché de la [`Conexion`], reiniciada y devuelta al soltarla) y [`Fila`] es
//! una VISTA de la fila actual que solo existe dentro de la función de retorno de `una` o
//! `filas`. Los punteros de texto y de BLOB que entrega SQLite mueren en el siguiente
//! `step`/`reset`; por eso las lecturas por referencia (`texto`, `bytes`) cuelgan de `&Fila`, y
//! como el tipo de retorno `T` de la función no puede mencionar la vida de ese préstamo, el
//! borrow checker impide que una referencia escape de la fila.
//!
//! Puerta pública: [`Sentencia`] y [`Fila`].

#![expect(
    unsafe_code,
    reason = "frontera FFI con la SQLite adoptada: preparación, enlace y lectura de sentencias"
)]

use super::conexion::{error_propio, Conexion};
use super::ffi;
use super::valor::{Ligable, Valor};
use crate::error::ErrorSqlite;
use std::ffi::{c_char, c_int, CStr};
use std::marker::PhantomData;
use std::ptr::NonNull;

/// Sentencia preparada, prestada de la caché de su [`Conexion`].
pub struct Sentencia<'c> {
    stmt: NonNull<ffi::Stmt>,
    conexion: &'c Conexion,
    /// `Some` si viene de la caché (vuelve a ella al soltarla); `None` si es de un solo uso y
    /// se finaliza.
    sql: Option<&'static str>,
    parametros: i32,
    columnas: i32,
}

impl<'c> Sentencia<'c> {
    pub(super) fn nueva(
        conexion: &'c Conexion,
        stmt: NonNull<ffi::Stmt>,
        sql: Option<&'static str>,
    ) -> Sentencia<'c> {
        // SAFETY: `stmt` es una sentencia preparada viva que acabamos de recibir (de la caché o
        // de `prepare`); estas dos consultas solo leen metadatos fijos.
        let (parametros, columnas) = unsafe {
            (
                ffi::sqlite3_bind_parameter_count(stmt.as_ptr()),
                ffi::sqlite3_column_count(stmt.as_ptr()),
            )
        };
        Sentencia {
            stmt,
            conexion,
            sql,
            parametros,
            columnas,
        }
    }

    fn comprobar(&self, codigo: c_int) -> Result<(), ErrorSqlite> {
        self.conexion.comprobar(codigo, self.sql)
    }

    /// Liga NULL al parámetro `i` (desde 1).
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si `i` está fuera del rango de parámetros de la sentencia.
    pub fn ligar_nulo(&mut self, i: i32) -> Result<(), ErrorSqlite> {
        // SAFETY: `self.stmt` es una sentencia viva y reiniciada; un índice fuera de rango lo
        // devuelve SQLite como `SQLITE_RANGE`.
        let codigo = unsafe { ffi::sqlite3_bind_null(self.stmt.as_ptr(), i) };
        self.comprobar(codigo)
    }

    /// Liga un entero de 64 bits al parámetro `i`.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si `i` está fuera del rango de parámetros de la sentencia.
    pub fn ligar_entero(&mut self, i: i32, v: i64) -> Result<(), ErrorSqlite> {
        // SAFETY: igual que `ligar_nulo`.
        let codigo = unsafe { ffi::sqlite3_bind_int64(self.stmt.as_ptr(), i, v) };
        self.comprobar(codigo)
    }

    /// Liga un `REAL` al parámetro `i`.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si `i` está fuera del rango de parámetros de la sentencia.
    pub fn ligar_real(&mut self, i: i32, v: f64) -> Result<(), ErrorSqlite> {
        // SAFETY: igual que `ligar_nulo`.
        let codigo = unsafe { ffi::sqlite3_bind_double(self.stmt.as_ptr(), i, v) };
        self.comprobar(codigo)
    }

    /// Liga un texto UTF-8 (puede llevar ceros: se pasa la longitud). SQLite lo COPIA
    /// (`SQLITE_TRANSIENT`), así que el préstamo termina al volver.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si el texto no cabe en la longitud admitida por SQLite o `i` está fuera de
    /// rango.
    pub fn ligar_texto(&mut self, i: i32, v: &str) -> Result<(), ErrorSqlite> {
        let n = self.longitud(v.len())?;
        // SAFETY: `v` es memoria válida de `n` bytes durante la llamada y SQLite la copia
        // antes de volver (`SQLITE_TRANSIENT`); `self.stmt` es una sentencia viva. Un `&str`
        // vacío tiene puntero no nulo (colgante pero no nulo), que es lo que distingue un
        // texto vacío de NULL.
        let codigo = unsafe {
            ffi::sqlite3_bind_text(
                self.stmt.as_ptr(),
                i,
                v.as_ptr().cast::<c_char>(),
                n,
                ffi::SQLITE_TRANSIENT,
            )
        };
        self.comprobar(codigo)
    }

    /// Liga un BLOB. Como el texto, SQLite lo copia. Un BLOB vacío se liga vacío, no NULL:
    /// un `&[u8]` de Rust nunca tiene puntero nulo, y es justo lo que `sqlite3_bind_blob`
    /// exige para no confundirlo con NULL.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si el BLOB no cabe en la longitud admitida por SQLite o `i` está fuera de
    /// rango.
    pub fn ligar_bytes(&mut self, i: i32, v: &[u8]) -> Result<(), ErrorSqlite> {
        let n = self.longitud(v.len())?;
        // SAFETY: igual que `ligar_texto`.
        let codigo = unsafe {
            ffi::sqlite3_bind_blob(
                self.stmt.as_ptr(),
                i,
                v.as_ptr().cast(),
                n,
                ffi::SQLITE_TRANSIENT,
            )
        };
        self.comprobar(codigo)
    }

    /// Longitud en `c_int` o `SQLITE_TOOBIG`: SQLite no admite más de 2 GiB por valor.
    fn longitud(&self, n: usize) -> Result<c_int, ErrorSqlite> {
        c_int::try_from(n)
            .map_err(|_| error_propio(ffi::SQLITE_TOOBIG, "valor de más de 2 GiB", self.sql))
    }

    /// Liga TODOS los parámetros. Exige el número exacto: con menos, los que faltaran se
    /// quedarían con el valor de la ejecución anterior (o NULL), un fallo silencioso.
    fn ligar_todos(&mut self, p: &[&dyn Ligable]) -> Result<(), ErrorSqlite> {
        if usize::try_from(self.parametros).ok() != Some(p.len()) {
            return Err(error_propio(
                ffi::SQLITE_RANGE,
                format!(
                    "la sentencia espera {} parámetros y recibió {}",
                    self.parametros,
                    p.len()
                ),
                self.sql,
            ));
        }
        for (indice, valor) in p.iter().enumerate() {
            // Los índices de SQLite empiezan en 1; el número está acotado por
            // `parametros`, que cabe en un `c_int`.
            valor.ligar(self, indice as i32 + 1)?;
        }
        Ok(())
    }

    /// Avanza un paso: `true` si hay fila, `false` si terminó.
    fn avanzar(&mut self) -> Result<bool, ErrorSqlite> {
        // SAFETY: `self.stmt` es una sentencia viva con sus parámetros ligados.
        let codigo = unsafe { ffi::sqlite3_step(self.stmt.as_ptr()) };
        match codigo {
            ffi::SQLITE_ROW => Ok(true),
            ffi::SQLITE_DONE => Ok(false),
            otro => Err(self.conexion.error(otro, self.sql)),
        }
    }

    /// Reinicia la sentencia. Es obligatorio al terminar cada uso, no solo al soltarla: una
    /// `SELECT` sin reiniciar mantiene abierta una lectura, que bloquea el punto de control
    /// del WAL y hace crecer el fichero de diario.
    ///
    /// El código que devuelve repite el error del último `step` (que ya se informó), así que
    /// se ignora.
    fn reiniciar(&mut self) {
        // SAFETY: `self.stmt` es una sentencia viva.
        unsafe { ffi::sqlite3_reset(self.stmt.as_ptr()) };
    }

    /// Ejecuta una sentencia sin resultados (`INSERT`, `UPDATE`, `DELETE`, DDL). Devuelve
    /// las filas cambiadas por la última sentencia de escritura de la conexión
    /// ([`Conexion::cambios`]): solo es significativo para `INSERT`/`UPDATE`/`DELETE`. Si la
    /// sentencia devolviera filas, se descartan.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si falla el ligado de algún parámetro o la ejecución (restricción violada,
    /// base ocupada, disco lleno).
    pub fn ejecutar(&mut self, p: &[&dyn Ligable]) -> Result<u64, ErrorSqlite> {
        let resultado = self.ligar_todos(p).and_then(|()| {
            while self.avanzar()? {}
            Ok(self.conexion.cambios())
        });
        self.reiniciar();
        resultado
    }

    /// Ejecuta y lee, como mucho, la primera fila con `f`. `None` si no hay ninguna.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si falla el ligado, la ejecución o el propio `f` al leer la fila.
    pub fn una<T>(
        &mut self,
        p: &[&dyn Ligable],
        f: impl FnOnce(&Fila<'_>) -> Result<T, ErrorSqlite>,
    ) -> Result<Option<T>, ErrorSqlite> {
        let resultado = self.ligar_todos(p).and_then(|()| {
            if self.avanzar()? {
                f(&self.fila()).map(Some)
            } else {
                Ok(None)
            }
        });
        self.reiniciar();
        resultado
    }

    /// Ejecuta y lee todas las filas con `f`, en el orden en que salen.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si falla el ligado, la ejecución o el propio `f` en alguna fila.
    pub fn filas<T>(
        &mut self,
        p: &[&dyn Ligable],
        mut f: impl FnMut(&Fila<'_>) -> Result<T, ErrorSqlite>,
    ) -> Result<Vec<T>, ErrorSqlite> {
        let resultado = self.ligar_todos(p).and_then(|()| {
            let mut salida = Vec::new();
            while self.avanzar()? {
                salida.push(f(&self.fila())?);
            }
            Ok(salida)
        });
        self.reiniciar();
        resultado
    }

    fn fila(&self) -> Fila<'_> {
        Fila {
            stmt: self.stmt,
            columnas: usize::try_from(self.columnas).unwrap_or(0),
            sql: self.sql,
            _prestamo: PhantomData,
        }
    }
}

impl Drop for Sentencia<'_> {
    /// Reinicia (por si se soltó a medias, p. ej. por un `?` de quien la usaba) y la devuelve
    /// a la caché, o la finaliza si era de un solo uso.
    fn drop(&mut self) {
        self.reiniciar();
        match self.sql {
            Some(sql) => self.conexion.devolver(sql, self.stmt),
            None => Conexion::finalizar(self.stmt),
        }
    }
}

/// Vista de la fila actual. Solo vive dentro de la función de retorno de
/// [`Sentencia::una`] y [`Sentencia::filas`].
pub struct Fila<'s> {
    stmt: NonNull<ffi::Stmt>,
    columnas: usize,
    sql: Option<&'static str>,
    _prestamo: PhantomData<&'s ()>,
}

impl Fila<'_> {
    /// Número de columnas del resultado.
    pub fn columnas(&self) -> usize {
        self.columnas
    }

    fn indice(&self, i: usize) -> Result<c_int, ErrorSqlite> {
        if i < self.columnas {
            // `columnas` viene de un `c_int`, así que `i < columnas` cabe en `c_int`.
            Ok(i as c_int)
        } else {
            Err(error_propio(
                ffi::SQLITE_RANGE,
                format!(
                    "columna {i} fuera de rango (el resultado tiene {})",
                    self.columnas
                ),
                self.sql,
            ))
        }
    }

    fn tipo(&self, i: usize) -> Result<c_int, ErrorSqlite> {
        let c = self.indice(i)?;
        // SAFETY: `self.stmt` está en una fila (`SQLITE_ROW`) y `c` es una columna válida.
        Ok(unsafe { ffi::sqlite3_column_type(self.stmt.as_ptr(), c) })
    }

    fn error_de_tipo(&self, i: usize, esperado: &str, real: c_int) -> ErrorSqlite {
        let nombre = match real {
            ffi::SQLITE_INTEGER => "INTEGER",
            ffi::SQLITE_FLOAT => "REAL",
            ffi::SQLITE_TEXT => "TEXT",
            ffi::SQLITE_BLOB => "BLOB",
            _ => "NULL",
        };
        error_propio(
            ffi::SQLITE_MISUSE,
            format!("columna {i}: se esperaba {esperado} y la celda es {nombre}"),
            self.sql,
        )
    }

    /// ¿La celda es NULL?
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si `i` está fuera del rango de columnas.
    pub fn es_nulo(&self, i: usize) -> Result<bool, ErrorSqlite> {
        Ok(self.tipo(i)? == ffi::SQLITE_NULL)
    }

    /// Nombre de la columna (el alias, si lo hay).
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si `i` está fuera del rango de columnas o el nombre no es UTF-8.
    pub fn nombre(&self, i: usize) -> Result<&str, ErrorSqlite> {
        let c = self.indice(i)?;
        // SAFETY: `c` es una columna válida; devuelve un puntero a texto terminado en cero que
        // vive hasta que la sentencia se reinicie o finalice, es decir, más que esta `Fila`.
        let p = unsafe { ffi::sqlite3_column_name(self.stmt.as_ptr(), c) };
        if p.is_null() {
            return Err(error_propio(
                ffi::SQLITE_NOMEM,
                "sin memoria al leer el nombre",
                self.sql,
            ));
        }
        // SAFETY: `p` no es nulo y apunta a una cadena C válida (ver arriba).
        unsafe { CStr::from_ptr(p) }
            .to_str()
            .map_err(|_| error_propio(ffi::SQLITE_ERROR, "nombre de columna no UTF-8", self.sql))
    }

    /// Entero de una celda `INTEGER`; error con cualquier otro tipo (incluido NULL).
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si `i` está fuera de rango o la celda no es `INTEGER`.
    pub fn entero(&self, i: usize) -> Result<i64, ErrorSqlite> {
        let t = self.tipo(i)?;
        if t != ffi::SQLITE_INTEGER {
            return Err(self.error_de_tipo(i, "INTEGER", t));
        }
        // SAFETY: fila válida, columna en rango y de tipo INTEGER.
        Ok(unsafe { ffi::sqlite3_column_int64(self.stmt.as_ptr(), i as c_int) })
    }

    /// Número de una celda `INTEGER` o `REAL`, como el `Number` de JavaScript: es la lectura
    /// de paridad para las columnas que Node trata como número (`recall_count` guarda reales
    /// en 47 filas de una base real, herencia documentada en `db.js`).
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si `i` está fuera de rango o la celda no es `INTEGER` ni `REAL`.
    pub fn numero(&self, i: usize) -> Result<f64, ErrorSqlite> {
        let t = self.tipo(i)?;
        let c = i as c_int;
        if t == ffi::SQLITE_INTEGER {
            // SAFETY: fila válida, columna en rango y de tipo INTEGER.
            let v = unsafe { ffi::sqlite3_column_int64(self.stmt.as_ptr(), c) };
            Ok(v as f64)
        } else if t == ffi::SQLITE_FLOAT {
            // SAFETY: fila válida, columna en rango y de tipo REAL.
            Ok(unsafe { ffi::sqlite3_column_double(self.stmt.as_ptr(), c) })
        } else {
            Err(self.error_de_tipo(i, "INTEGER o REAL", t))
        }
    }

    /// Texto de una celda `TEXT`. UTF-8 inválido es un error tipado, nunca un pánico ni una
    /// sustitución silenciosa: el dato estaría dañado.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si `i` está fuera de rango, la celda no es `TEXT` o su contenido no es
    /// UTF-8.
    pub fn texto(&self, i: usize) -> Result<&str, ErrorSqlite> {
        let t = self.tipo(i)?;
        if t != ffi::SQLITE_TEXT {
            return Err(self.error_de_tipo(i, "TEXT", t));
        }
        let c = i as c_int;
        // Orden obligado por SQLite: primero `column_text`, luego `column_bytes`.
        // SAFETY: fila válida y columna TEXT en rango.
        let p = unsafe { ffi::sqlite3_column_text(self.stmt.as_ptr(), c) };
        // SAFETY: igual; es la longitud del texto que acaba de devolver la línea anterior.
        let n = unsafe { ffi::sqlite3_column_bytes(self.stmt.as_ptr(), c) };
        if p.is_null() {
            // Solo ocurre sin memoria; un texto vacío viene como puntero no nulo y longitud 0.
            return Err(error_propio(
                ffi::SQLITE_NOMEM,
                "sin memoria al leer texto",
                self.sql,
            ));
        }
        // SAFETY: `p` apunta a `n` bytes válidos hasta el próximo `step`/`reset` de la
        // sentencia; la referencia devuelta cuelga de `&self` y esta `Fila` no sobrevive al
        // paso (la crea `una`/`filas` y la suelta antes de avanzar).
        let bytes = unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n as usize) };
        std::str::from_utf8(bytes).map_err(|e| {
            error_propio(
                ffi::SQLITE_ERROR,
                format!("columna {i}: texto no es UTF-8 válido ({e})"),
                self.sql,
            )
        })
    }

    /// Bytes de una celda `BLOB`.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si `i` está fuera de rango o la celda no es `BLOB`.
    pub fn bytes(&self, i: usize) -> Result<&[u8], ErrorSqlite> {
        let t = self.tipo(i)?;
        if t != ffi::SQLITE_BLOB {
            return Err(self.error_de_tipo(i, "BLOB", t));
        }
        let c = i as c_int;
        // SAFETY: fila válida y columna BLOB en rango; `column_blob` antes de `column_bytes`.
        let p = unsafe { ffi::sqlite3_column_blob(self.stmt.as_ptr(), c) };
        // SAFETY: igual; longitud del BLOB que acaba de devolverse.
        let n = unsafe { ffi::sqlite3_column_bytes(self.stmt.as_ptr(), c) };
        if p.is_null() || n <= 0 {
            // SQLite devuelve un puntero nulo para un BLOB de longitud cero.
            return Ok(&[]);
        }
        // SAFETY: `p` apunta a `n` bytes válidos hasta el próximo `step`/`reset`; la
        // referencia cuelga de `&self` (ver `texto`).
        Ok(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n as usize) })
    }

    /// Aplica `f` si la celda no es NULL; `None` si lo es.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si `i` está fuera de rango o falla `f`.
    pub fn opcional<T>(
        &self,
        i: usize,
        f: impl Fn(&Self, usize) -> Result<T, ErrorSqlite>,
    ) -> Result<Option<T>, ErrorSqlite> {
        if self.es_nulo(i)? {
            Ok(None)
        } else {
            f(self, i).map(Some)
        }
    }

    /// La celda con su tipo dinámico (huellas y volcados, donde el tipo importa).
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si `i` está fuera del rango de columnas.
    pub fn valor(&self, i: usize) -> Result<Valor, ErrorSqlite> {
        Ok(match self.tipo(i)? {
            ffi::SQLITE_INTEGER => Valor::Entero(self.entero(i)?),
            ffi::SQLITE_FLOAT => Valor::Real(self.numero(i)?),
            ffi::SQLITE_TEXT => Valor::Texto(self.texto(i)?.to_owned()),
            ffi::SQLITE_BLOB => Valor::Bytes(self.bytes(i)?.to_vec()),
            _ => Valor::Nulo,
        })
    }
}
