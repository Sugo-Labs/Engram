//! Declaraciones a mano de la API de C de la SQLite adoptada: tipos opacos, constantes y las
//! 46 funciones que usa el envoltorio (las 45 de la especificación más `sqlite3_result_int64`). Aquí NO hay lógica: la lógica, y el comentario
//! `SAFETY` de cada llamada, viven en quien las usa (`conexion`, `sentencia`, `funcion`), igual
//! que en `tuberia/transporte/windows/ffi.rs`.
//!
//! Por qué a mano y sin `#[link]`: cero crates (ni `libsqlite3-sys` ni `bindgen`), y el enlace
//! lo da `motor/build.rs` (que compila `adoptadas/sqlite/sqlite3.c` y emite la directiva de
//! enlace estático). Una errata en una constante se pagaría con un comportamiento extraño de
//! C, no con un error de compilación: por eso todas se declaran con [`constantes!`], que
//! además fabrica la tabla [`TODAS`] contra la que la prueba compara `sqlite3.h` línea a línea.
//!
//! Puerta pública: los tipos opacos ([`Sqlite3`], [`Stmt`], [`Contexto`], [`ValorC`],
//! [`Respaldo`]), las constantes y el bloque `extern "C"`.

// Las constantes espejan la cabecera y las vigila una prueba; algunas (los códigos extendidos
// de restricción, que `ErrorSqlite::clase` compara por valor desde `error.rs`) solo se leen en
// las pruebas. Se declaran igualmente: son la fuente contrastada de esos números.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "las constantes espejan la cabecera de la SQLite; algunas solo se leen en pruebas"
    )
)]

use std::ffi::{c_char, c_int, c_void};

/// Tipo opaco sin campos: Rust solo maneja punteros a él (`sqlite3`).
#[repr(C)]
pub struct Sqlite3 {
    _privado: [u8; 0],
}

/// Sentencia preparada (`sqlite3_stmt`).
#[repr(C)]
pub struct Stmt {
    _privado: [u8; 0],
}

/// Contexto de una llamada a una función de usuario (`sqlite3_context`).
#[repr(C)]
pub struct Contexto {
    _privado: [u8; 0],
}

/// Valor dinámico de SQLite (`sqlite3_value`), argumento de una función de usuario.
#[repr(C)]
pub struct ValorC {
    _privado: [u8; 0],
}

/// Copia en caliente en curso (`sqlite3_backup`).
#[repr(C)]
pub struct Respaldo {
    _privado: [u8; 0],
}

/// Declara las constantes de `sqlite3.h` que usa el envoltorio, todas como `c_int`, y la tabla
/// `TODAS` (nombre, valor) que consume la prueba de contraste con la cabecera. Una sola lista:
/// no se puede declarar una constante sin que la prueba la vigile.
macro_rules! constantes {
    ($($nombre:ident = $valor:expr;)*) => {
        $(pub const $nombre: c_int = $valor;)*
        /// Todas las constantes con el nombre que tienen en `sqlite3.h`.
        #[cfg(test)]
        pub(super) const TODAS: &[(&str, c_int)] = &[$((stringify!($nombre), $nombre)),*];
    };
}

constantes! {
    // Códigos de resultado primarios.
    SQLITE_OK = 0;
    SQLITE_ERROR = 1;
    SQLITE_BUSY = 5;
    SQLITE_LOCKED = 6;
    SQLITE_NOMEM = 7;
    SQLITE_READONLY = 8;
    SQLITE_IOERR = 10;
    SQLITE_CORRUPT = 11;
    SQLITE_FULL = 13;
    SQLITE_CANTOPEN = 14;
    SQLITE_TOOBIG = 18;
    SQLITE_CONSTRAINT = 19;
    SQLITE_MISUSE = 21;
    SQLITE_RANGE = 25;
    SQLITE_NOTADB = 26;
    SQLITE_ROW = 100;
    SQLITE_DONE = 101;
    // Códigos extendidos de restricción (los que `ErrorSqlite::clase` distingue).
    SQLITE_CONSTRAINT_CHECK = SQLITE_CONSTRAINT | (1 << 8);
    SQLITE_CONSTRAINT_FOREIGNKEY = SQLITE_CONSTRAINT | (3 << 8);
    SQLITE_CONSTRAINT_NOTNULL = SQLITE_CONSTRAINT | (5 << 8);
    SQLITE_CONSTRAINT_PRIMARYKEY = SQLITE_CONSTRAINT | (6 << 8);
    SQLITE_CONSTRAINT_UNIQUE = SQLITE_CONSTRAINT | (8 << 8);
    // Banderas de apertura.
    SQLITE_OPEN_READONLY = 0x0000_0001;
    SQLITE_OPEN_READWRITE = 0x0000_0002;
    SQLITE_OPEN_CREATE = 0x0000_0004;
    SQLITE_OPEN_EXRESCODE = 0x0200_0000;
    // Tipos de columna y de valor.
    SQLITE_INTEGER = 1;
    SQLITE_FLOAT = 2;
    SQLITE_TEXT = 3;
    SQLITE_BLOB = 4;
    SQLITE_NULL = 5;
    // Funciones de usuario y preparación.
    SQLITE_UTF8 = 1;
    SQLITE_DETERMINISTIC = 0x0000_0800;
    SQLITE_INNOCUOUS = 0x0020_0000;
    SQLITE_PREPARE_PERSISTENT = 0x01;
    // Configuración de la conexión (`sqlite3_db_config`).
    SQLITE_DBCONFIG_DEFENSIVE = 1010;
    SQLITE_DBCONFIG_WRITABLE_SCHEMA = 1011;
    // Modos del punto de control del WAL.
    SQLITE_CHECKPOINT_PASSIVE = 0;
    SQLITE_CHECKPOINT_FULL = 1;
    SQLITE_CHECKPOINT_RESTART = 2;
    SQLITE_CHECKPOINT_TRUNCATE = 3;
}

/// `SQLITE_TRANSIENT`: el destructor «-1», que pide a SQLite copiar el dato antes de volver.
/// En C es `((sqlite3_destructor_type)-1)`, un puntero a función con el valor -1. Se declara
/// como `isize`: en todas las plataformas objetivo un puntero a función mide lo que un
/// puntero y se pasa en el mismo registro, así que la llamada es equivalente (y evita un
/// `transmute` de un entero a puntero a función). Fuera de [`constantes!`] porque no es `c_int`.
pub const SQLITE_TRANSIENT: isize = -1;

/// Función escalar de usuario: `void (*)(sqlite3_context*, int, sqlite3_value**)`.
pub type FuncionEscalar = unsafe extern "C" fn(*mut Contexto, c_int, *mut *mut ValorC);

/// Destructor de los datos de una función de usuario: `void (*)(void*)`.
pub type Destructor = unsafe extern "C" fn(*mut c_void);

extern "C" {
    // --- Conexión (12) ---
    pub fn sqlite3_open_v2(
        nombre: *const c_char,
        db: *mut *mut Sqlite3,
        banderas: c_int,
        vfs: *const c_char,
    ) -> c_int;
    pub fn sqlite3_close_v2(db: *mut Sqlite3) -> c_int;
    pub fn sqlite3_extended_result_codes(db: *mut Sqlite3, activar: c_int) -> c_int;
    pub fn sqlite3_errmsg(db: *mut Sqlite3) -> *const c_char;
    pub fn sqlite3_busy_timeout(db: *mut Sqlite3, milisegundos: c_int) -> c_int;
    pub fn sqlite3_exec(
        db: *mut Sqlite3,
        sql: *const c_char,
        retorno: *const c_void,
        argumento: *mut c_void,
        error: *mut *mut c_char,
    ) -> c_int;
    /// Variádica: Rust la declara con `...`. Con `SQLITE_DBCONFIG_DEFENSIVE` y
    /// `SQLITE_DBCONFIG_WRITABLE_SCHEMA` recibe `(int, int*)`.
    pub fn sqlite3_db_config(db: *mut Sqlite3, operacion: c_int, ...) -> c_int;
    pub fn sqlite3_changes64(db: *mut Sqlite3) -> i64;
    pub fn sqlite3_last_insert_rowid(db: *mut Sqlite3) -> i64;
    pub fn sqlite3_get_autocommit(db: *mut Sqlite3) -> c_int;
    pub fn sqlite3_libversion_number() -> c_int;
    pub fn sqlite3_threadsafe() -> c_int;

    // --- Sentencias (18) ---
    pub fn sqlite3_prepare_v3(
        db: *mut Sqlite3,
        sql: *const c_char,
        longitud: c_int,
        banderas: c_int,
        sentencia: *mut *mut Stmt,
        cola: *mut *const c_char,
    ) -> c_int;
    pub fn sqlite3_step(s: *mut Stmt) -> c_int;
    pub fn sqlite3_reset(s: *mut Stmt) -> c_int;
    pub fn sqlite3_finalize(s: *mut Stmt) -> c_int;
    pub fn sqlite3_bind_parameter_count(s: *mut Stmt) -> c_int;
    pub fn sqlite3_bind_null(s: *mut Stmt, i: c_int) -> c_int;
    pub fn sqlite3_bind_int64(s: *mut Stmt, i: c_int, v: i64) -> c_int;
    pub fn sqlite3_bind_double(s: *mut Stmt, i: c_int, v: f64) -> c_int;
    pub fn sqlite3_bind_text(
        s: *mut Stmt,
        i: c_int,
        texto: *const c_char,
        n: c_int,
        destructor: isize,
    ) -> c_int;
    pub fn sqlite3_bind_blob(
        s: *mut Stmt,
        i: c_int,
        datos: *const c_void,
        n: c_int,
        destructor: isize,
    ) -> c_int;
    pub fn sqlite3_column_count(s: *mut Stmt) -> c_int;
    pub fn sqlite3_column_name(s: *mut Stmt, i: c_int) -> *const c_char;
    pub fn sqlite3_column_type(s: *mut Stmt, i: c_int) -> c_int;
    pub fn sqlite3_column_int64(s: *mut Stmt, i: c_int) -> i64;
    pub fn sqlite3_column_double(s: *mut Stmt, i: c_int) -> f64;
    pub fn sqlite3_column_text(s: *mut Stmt, i: c_int) -> *const c_char;
    pub fn sqlite3_column_blob(s: *mut Stmt, i: c_int) -> *const c_void;
    pub fn sqlite3_column_bytes(s: *mut Stmt, i: c_int) -> c_int;

    // --- Funciones de usuario (12) ---
    pub fn sqlite3_create_function_v2(
        db: *mut Sqlite3,
        nombre: *const c_char,
        argumentos: c_int,
        representacion: c_int,
        datos: *mut c_void,
        escalar: Option<FuncionEscalar>,
        paso: Option<FuncionEscalar>,
        final_: Option<unsafe extern "C" fn(*mut Contexto)>,
        destructor: Option<Destructor>,
    ) -> c_int;
    pub fn sqlite3_user_data(c: *mut Contexto) -> *mut c_void;
    pub fn sqlite3_value_type(v: *mut ValorC) -> c_int;
    pub fn sqlite3_value_int64(v: *mut ValorC) -> i64;
    pub fn sqlite3_value_double(v: *mut ValorC) -> f64;
    pub fn sqlite3_value_text(v: *mut ValorC) -> *const c_char;
    pub fn sqlite3_value_bytes(v: *mut ValorC) -> c_int;
    pub fn sqlite3_result_null(c: *mut Contexto);
    pub fn sqlite3_result_double(c: *mut Contexto, v: f64);
    pub fn sqlite3_result_int64(c: *mut Contexto, v: i64);
    pub fn sqlite3_result_text(c: *mut Contexto, texto: *const c_char, n: c_int, destructor: isize);
    pub fn sqlite3_result_error(c: *mut Contexto, mensaje: *const c_char, n: c_int);

    // --- Copia en caliente y WAL (4) ---
    pub fn sqlite3_backup_init(
        destino: *mut Sqlite3,
        nombre_destino: *const c_char,
        origen: *mut Sqlite3,
        nombre_origen: *const c_char,
    ) -> *mut Respaldo;
    pub fn sqlite3_backup_step(r: *mut Respaldo, paginas: c_int) -> c_int;
    pub fn sqlite3_backup_finish(r: *mut Respaldo) -> c_int;
    pub fn sqlite3_wal_checkpoint_v2(
        db: *mut Sqlite3,
        nombre: *const c_char,
        modo: c_int,
        registro: *mut c_int,
        punto_de_control: *mut c_int,
    ) -> c_int;
}

#[cfg(test)]
mod pruebas {
    //! Contraste de las constantes con `adoptadas/sqlite/sqlite3.h`: lee la cabecera, evalúa
    //! cada `#define` (con los `|` y `<<` de los códigos extendidos) y compara con el valor
    //! declarado arriba. Así una errata no pasa a C en silencio.

    use super::*;
    use std::collections::HashMap;
    use std::path::PathBuf;

    fn cabecera() -> String {
        let ruta = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("adoptadas")
            .join("sqlite")
            .join("sqlite3.h");
        std::fs::read_to_string(ruta).unwrap()
    }

    /// `#define NOMBRE valor` (admite `# define` con espacios), sin los macros con parámetros.
    fn definiciones(texto: &str) -> HashMap<String, String> {
        let mut mapa = HashMap::new();
        for linea in texto.lines() {
            let Some(resto) = linea.trim_start().strip_prefix('#') else {
                continue;
            };
            let Some(resto) = resto.trim_start().strip_prefix("define") else {
                continue;
            };
            if !resto.starts_with([' ', '\t']) {
                continue;
            }
            let resto = resto.trim_start();
            let fin = resto
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(resto.len());
            let (nombre, valor) = resto.split_at(fin);
            // El comentario de cola `/* ... */` no es parte del valor.
            let valor = valor.split("/*").next().unwrap_or("").trim();
            // Primera definición gana: dentro de `#ifdef` alternativos no se repite nada
            // de lo que nos importa.
            mapa.entry(nombre.to_string())
                .or_insert_with(|| valor.to_string());
        }
        mapa
    }

    /// Evaluador mínimo de las expresiones de la cabecera: enteros decimales y hexadecimales,
    /// nombres de otras definiciones, paréntesis, `<<` y `|` (con la precedencia de C).
    struct Evaluador<'a> {
        definiciones: &'a HashMap<String, String>,
        fichas: Vec<String>,
        pos: usize,
    }

    impl Evaluador<'_> {
        fn nuevo<'a>(definiciones: &'a HashMap<String, String>, texto: &str) -> Evaluador<'a> {
            let mut fichas = Vec::new();
            let mut actual = String::new();
            let cerrar = |actual: &mut String, fichas: &mut Vec<String>| {
                if !actual.is_empty() {
                    fichas.push(std::mem::take(actual));
                }
            };
            let caracteres: Vec<char> = texto.chars().collect();
            let mut i = 0;
            while i < caracteres.len() {
                let c = caracteres[i];
                if c.is_ascii_alphanumeric() || c == '_' {
                    actual.push(c);
                } else {
                    cerrar(&mut actual, &mut fichas);
                    if c == '<' && caracteres.get(i + 1) == Some(&'<') {
                        fichas.push("<<".into());
                        i += 1;
                    } else if "()|".contains(c) {
                        fichas.push(c.to_string());
                    }
                }
                i += 1;
            }
            cerrar(&mut actual, &mut fichas);
            Evaluador {
                definiciones,
                fichas,
                pos: 0,
            }
        }

        fn o(&mut self) -> i64 {
            let mut v = self.desplazamiento();
            while self.fichas.get(self.pos).map(String::as_str) == Some("|") {
                self.pos += 1;
                v |= self.desplazamiento();
            }
            v
        }

        fn desplazamiento(&mut self) -> i64 {
            let mut v = self.primario();
            while self.fichas.get(self.pos).map(String::as_str) == Some("<<") {
                self.pos += 1;
                v <<= self.primario();
            }
            v
        }

        fn primario(&mut self) -> i64 {
            let ficha = self.fichas[self.pos].clone();
            self.pos += 1;
            if ficha == "(" {
                let v = self.o();
                assert_eq!(self.fichas[self.pos], ")");
                self.pos += 1;
                v
            } else if let Some(hex) = ficha.strip_prefix("0x") {
                i64::from_str_radix(hex, 16).unwrap()
            } else if ficha.as_bytes()[0].is_ascii_digit() {
                ficha.parse().unwrap()
            } else {
                let texto = self.definiciones[&ficha].clone();
                Evaluador::nuevo(self.definiciones, &texto).o()
            }
        }
    }

    #[test]
    fn las_constantes_coinciden_con_sqlite3_h() {
        let cab = cabecera();
        let mapa = definiciones(&cab);
        assert!(!super::TODAS.is_empty());
        for (nombre, valor) in super::TODAS {
            // En la cabecera `SQLITE_TEXT` se define como alias de `SQLITE3_TEXT`.
            let origen = mapa
                .get(*nombre)
                .unwrap_or_else(|| panic!("{nombre} no está definida en sqlite3.h"));
            let esperado = Evaluador::nuevo(&mapa, origen).o();
            assert_eq!(
                i64::from(*valor),
                esperado,
                "{nombre} vale {valor} en ffi.rs y «{origen}» ({esperado}) en sqlite3.h"
            );
        }
    }

    #[test]
    fn el_destructor_transitorio_es_menos_uno() {
        let mapa = definiciones(&cabecera());
        let origen = &mapa["SQLITE_TRANSIENT"];
        assert!(
            origen.replace(' ', "").ends_with(")-1)"),
            "SQLITE_TRANSIENT ya no es «-1» en sqlite3.h: {origen}"
        );
        assert_eq!(SQLITE_TRANSIENT, -1);
    }
}
