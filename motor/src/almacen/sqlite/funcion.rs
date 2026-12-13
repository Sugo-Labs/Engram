//! Funciones de usuario (escalares) escritas en Rust y registradas en una conexión.
//!
//! Un solo trampolín de C para todas: los datos de aplicación de cada función son una caja con
//! su `fn` de Rust, y el trampolín la recupera con `sqlite3_user_data`. Así añadir una función
//! no añade `unsafe`.
//!
//! Dos protecciones deliberadas: (1) un pánico de Rust NO puede cruzar la frontera hacia C
//! (comportamiento indefinido): se captura y se devuelve como error de SQL; (2) las funciones
//! se registran como deterministas e «inocuas», así que deben ser PURAS (sin estado ni E/S).
//!
//! Puerta pública: [`FuncionUsuario`] y `Conexion::registrar_funcion`.

#![expect(
    unsafe_code,
    reason = "frontera FFI con la SQLite adoptada: registro de funciones SQL y lectura de sus argumentos crudos"
)]

use super::conexion::Conexion;
use super::ffi;
use super::valor::{Valor, ValorSql};
use crate::error::ErrorSqlite;
use std::ffi::{c_int, c_void, CStr};

/// Función escalar de usuario: recibe los argumentos y devuelve un valor o el texto de un
/// error (que SQLite propaga como error de la sentencia).
pub type FuncionUsuario = fn(&[ValorSql<'_>]) -> Result<Valor, String>;

/// Datos de aplicación de una función registrada (lo que recupera el trampolín).
struct Datos {
    funcion: FuncionUsuario,
}

impl Conexion {
    /// Registra una función escalar con `argumentos` parámetros (-1 = cualquier número).
    ///
    /// Va marcada `SQLITE_UTF8 | SQLITE_DETERMINISTIC | SQLITE_INNOCUOUS`: determinista porque
    /// el planificador puede cachear o evaluar antes su resultado, e inocua para que valga
    /// con `trusted_schema = OFF`. Por eso la función debe ser pura. Ninguna función de
    /// usuario entra nunca en el esquema (disparadores, vistas, índices): así el fichero se
    /// abre con cualquier herramienta estándar.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si SQLite rechaza el registro (nombre o número de argumentos inválidos).
    pub fn registrar_funcion(
        &self,
        nombre: &'static CStr,
        argumentos: i32,
        funcion: FuncionUsuario,
    ) -> Result<(), ErrorSqlite> {
        let datos = Box::into_raw(Box::new(Datos { funcion })).cast::<c_void>();
        // SAFETY: `self.db()` es un `sqlite3*` abierto y vivo; `nombre` es una cadena C estática
        // terminada en cero. `datos` es una caja fugada que SQLite devolverá al trampolín y
        // liberará UNA vez con `liberar` (al reemplazar la función, cerrar la conexión o,
        // según la documentación de SQLite, si este mismo registro falla: por eso no se libera
        // aquí en el camino de error, sería una doble liberación). El trampolín es `unsafe
        // extern "C"` con la firma exacta que pide la API.
        let codigo = unsafe {
            ffi::sqlite3_create_function_v2(
                self.db(),
                nombre.as_ptr(),
                argumentos,
                ffi::SQLITE_UTF8 | ffi::SQLITE_DETERMINISTIC | ffi::SQLITE_INNOCUOUS,
                datos,
                Some(trampolin),
                None,
                None,
                Some(liberar),
            )
        };
        self.comprobar(codigo, None)
    }
}

/// Libera los datos de una función (`xDestroy`): reconstruye la caja que fugó el registro.
unsafe extern "C" fn liberar(datos: *mut c_void) {
    // SAFETY: `datos` es el puntero que `registrar_funcion` obtuvo de `Box::into_raw` de un
    // `Datos`, y SQLite llama a este destructor exactamente una vez por registro.
    drop(unsafe { Box::from_raw(datos.cast::<Datos>()) });
}

/// Trampolín de C (`xFunc`): lo único que pasa la frontera. Todo el trabajo y los bloques
/// `unsafe` documentados están en [`ejecutar_funcion`]; aquí solo se atrapa el pánico.
unsafe extern "C" fn trampolin(
    contexto: *mut ffi::Contexto,
    argc: c_int,
    argv: *mut *mut ffi::ValorC,
) {
    // La causa viaja en el error de SQLite (auditoría 09/12, M1-09): antes se descartaba.
    if let Err(causa) = crate::panico::capturar(|| ejecutar_funcion(contexto, argc, argv)) {
        responder_error(
            contexto,
            &format!("pánico en una función de usuario de Rust: {causa}"),
        );
    }
}

/// Lee los argumentos, llama a la `fn` de Rust y escribe el resultado.
fn ejecutar_funcion(contexto: *mut ffi::Contexto, argc: c_int, argv: *mut *mut ffi::ValorC) {
    // SAFETY: SQLite llama al trampolín con el contexto de esta invocación, vivo hasta que
    // vuelve; `sqlite3_user_data` devuelve el puntero que se pasó al registrar, que es un
    // `Datos` vivo hasta el destructor (nunca antes de que se cierre o reemplace la función).
    let datos = unsafe { &*ffi::sqlite3_user_data(contexto).cast::<Datos>() };

    let mut args: Vec<ValorSql<'_>> = Vec::with_capacity(usize::try_from(argc).unwrap_or(0));
    for i in 0..usize::try_from(argc).unwrap_or(0) {
        // SAFETY: `argv` apunta a `argc` valores válidos durante la llamada y `i < argc`.
        let v = unsafe { *argv.add(i) };
        match leer_argumento(v) {
            Ok(a) => args.push(a),
            Err(m) => return responder_error(contexto, &m),
        }
    }
    match (datos.funcion)(&args) {
        Ok(valor) => responder(contexto, &valor),
        Err(m) => responder_error(contexto, &m),
    }
}

fn leer_argumento<'a>(v: *mut ffi::ValorC) -> Result<ValorSql<'a>, String> {
    // SAFETY: `v` es un valor de SQLite válido durante la llamada a la función.
    let tipo = unsafe { ffi::sqlite3_value_type(v) };
    match tipo {
        ffi::SQLITE_NULL => Ok(ValorSql::Nulo),
        ffi::SQLITE_INTEGER => {
            // SAFETY: `v` es válido y de tipo INTEGER.
            let n = unsafe { ffi::sqlite3_value_int64(v) };
            Ok(ValorSql::Entero(n))
        }
        ffi::SQLITE_FLOAT => {
            // SAFETY: `v` es válido y de tipo REAL.
            let n = unsafe { ffi::sqlite3_value_double(v) };
            Ok(ValorSql::Real(n))
        }
        ffi::SQLITE_TEXT => {
            // Orden obligado: primero `value_text`, luego `value_bytes`.
            // SAFETY: `v` es válido y de tipo TEXT.
            let p = unsafe { ffi::sqlite3_value_text(v) };
            // SAFETY: igual; longitud del texto que acaba de devolverse.
            let n = unsafe { ffi::sqlite3_value_bytes(v) };
            if p.is_null() {
                return Err("sin memoria al leer un argumento de texto".to_string());
            }
            // SAFETY: `p` apunta a `n` bytes válidos mientras dure la llamada a la función; la
            // vida `'a` no sale de `ejecutar_funcion`, que no los guarda.
            let bytes = unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n as usize) };
            std::str::from_utf8(bytes)
                .map(ValorSql::Texto)
                .map_err(|_| "argumento de texto no UTF-8".to_string())
        }
        _ => Err("argumento BLOB no soportado".to_string()),
    }
}

fn responder(contexto: *mut ffi::Contexto, valor: &Valor) {
    // SAFETY (todas las ramas): `contexto` es el de la invocación en curso, vivo hasta volver.
    match valor {
        Valor::Nulo => {
            // SAFETY: ver arriba.
            unsafe { ffi::sqlite3_result_null(contexto) }
        }
        Valor::Entero(n) => {
            // SAFETY: ver arriba.
            unsafe { ffi::sqlite3_result_int64(contexto, *n) }
        }
        Valor::Real(n) => {
            // SAFETY: ver arriba.
            unsafe { ffi::sqlite3_result_double(contexto, *n) }
        }
        Valor::Texto(t) => match c_int::try_from(t.len()) {
            Ok(n) => {
                // SAFETY: `t` es memoria válida de `n` bytes y SQLite la copia (`TRANSIENT`).
                unsafe {
                    ffi::sqlite3_result_text(contexto, t.as_ptr().cast(), n, ffi::SQLITE_TRANSIENT)
                }
            }
            Err(_) => responder_error(contexto, "resultado de texto de más de 2 GiB"),
        },
        Valor::Bytes(_) => responder_error(contexto, "resultado BLOB no soportado"),
    }
}

fn responder_error(contexto: *mut ffi::Contexto, mensaje: &str) {
    let n = c_int::try_from(mensaje.len()).unwrap_or(c_int::MAX);
    // SAFETY: `contexto` es el de la invocación en curso; el mensaje son `n` bytes válidos que
    // SQLite copia antes de volver.
    unsafe { ffi::sqlite3_result_error(contexto, mensaje.as_ptr().cast(), n) };
}
