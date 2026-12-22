//! Conexión a una base SQLite: apertura y configuración (especificación §7.1), ejecución de
//! sentencias sueltas, caché de sentencias preparadas, transacciones y puntos de guardado,
//! `data_version`, punto de control del WAL y copia en caliente.
//!
//! Aquí vive la mayor parte del `unsafe` del envoltorio (con `sentencia.rs` y `funcion.rs`);
//! cada bloque lleva su `SAFETY`. La regla que lo sostiene: un [`Conexion`] es dueño único del
//! puntero `sqlite3*`, lo cierra en `Drop` DESPUÉS de finalizar las sentencias de su caché, y
//! las [`Sentencia`] prestan la conexión (`&'c Conexion`), de modo que el borrow checker
//! impide cerrarla con una sentencia viva.
//!
//! Puerta pública: [`Conexion`], [`ModoApertura`], [`Sincronizacion`], [`TipoTransaccion`],
//! [`PuntoGuardado`], [`ModoPuntoControl`] y [`comprobar_biblioteca`].

#![expect(
    unsafe_code,
    reason = "frontera FFI con la SQLite adoptada: único sitio que abre, cierra y consulta la conexión"
)]

use super::ffi;
use super::sentencia::Sentencia;
use super::valor::{Valor, ValorSql};
use crate::error::{ErrorAlmacen, ErrorSqlite};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, CStr, CString};
use std::path::{Path, PathBuf};
use std::ptr::{self, NonNull};
use std::time::Duration;

/// Número de versión de la SQLite adoptada (3.54.1). Subirla es una decisión explícita
/// (ver `adoptadas/sqlite/PROCEDENCIA.txt`): lo probado vale solo para esta compilación.
pub const VERSION_FIJADA: i32 = 3_054_001;

/// Modo de hilos con el que se compila (`SQLITE_THREADSAFE=2`, multihilo): una conexión
/// puede cambiar de hilo pero nunca la usan dos a la vez. Es lo que justifica `Send`.
pub const HILOS_FIJADOS: i32 = 2;

/// Espera por defecto ante una base ocupada, como `db.js:122` de Node.
const ESPERA_OCUPADO_MS: c_int = 3000;

/// Sentencias inactivas que la caché conserva por cada SQL. Más de una porque la misma
/// sentencia puede necesitarse dos veces a la vez (consulta anidada); no más de unas pocas
/// para que un bucle recursivo no deje cientos de sentencias vivas.
const MAX_INACTIVAS: usize = 4;

/// Reintentos de la copia en caliente ante `BUSY`/`LOCKED` y su espera: en WAL casi nunca
/// ocurre (el lector no bloquea al escritor); es un tope para no esperar para siempre.
const REINTENTOS_COPIA: u32 = 300;
const ESPERA_COPIA: Duration = Duration::from_millis(10);

/// Cómo se abre la base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModoApertura {
    /// Lectura y escritura; crea el fichero si no existe y fuerza el modo WAL.
    LecturaEscritura,
    /// Solo lectura: no escribe nada (ni cambia el modo del diario).
    SoloLectura,
    /// Escritura sobre una base YA existente sin tocar el modo del diario. El modo del diario es
    /// del fichero, no de la conexión: una comprobación de vida corta (el `integrity-check` de
    /// FTS5, que es un `INSERT` de control) necesita poder escribir pero no debe fijar WAL en una
    /// base que el usuario abrió en solo lectura. No crea el fichero.
    EscrituraSinDiario,
}

/// Durabilidad ante un corte de luz (`PRAGMA synchronous`, decisión 6 del dueño).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sincronizacion {
    /// `FULL`: ningún cambio confirmado se pierde (en WAL sincroniza en cada `COMMIT`).
    Completa,
    /// `NORMAL`: un corte de luz puede llevarse las últimas transacciones, nunca corromper.
    Normal,
}

/// Tipo de `BEGIN`. `Inmediata` toma el cerrojo de escritura ya (DA-7): evita el
/// `SQLITE_BUSY` a mitad de una transacción que empezó leyendo y luego escribe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoTransaccion {
    /// `BEGIN IMMEDIATE`: toma el cerrojo de escritura ya.
    Inmediata,
    /// `BEGIN DEFERRED`: el cerrojo se toma al primer cambio; para lecturas.
    Diferida,
}

/// Punto de guardado abierto (`SAVEPOINT`). El nombre lo genera un contador: no hay texto de
/// nadie en el SQL.
#[derive(Debug, PartialEq, Eq)]
pub struct PuntoGuardado(u64);

/// Modo de `sqlite3_wal_checkpoint_v2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModoPuntoControl {
    /// No espera a nadie.
    Pasivo,
    /// Espera a los escritores.
    Completo,
    /// Como `Completo` y además espera a los lectores.
    Reinicio,
    /// Como `Reinicio` y además deja el WAL a cero bytes (tras migrar y en las copias).
    Truncar,
}

/// Conexión a una base SQLite. `Send` pero no `Sync` (ver `unsafe impl Send` abajo y la caché
/// con `RefCell`): se mueve de hilo, nunca se comparte.
pub struct Conexion {
    db: NonNull<ffi::Sqlite3>,
    /// Sentencias preparadas inactivas por SQL. Solo `&'static str`: el tipo obliga a que todo
    /// el SQL de la caché sea una constante del programa.
    cache: RefCell<HashMap<&'static str, Vec<NonNull<ffi::Stmt>>>>,
    ruta: PathBuf,
    puntos: Cell<u64>,
    /// La transacción en curso quedó envenenada (ver [`Conexion::bloquear`]): toda sentencia
    /// nueva se rechaza hasta que su dueño la suelte.
    bloqueada: Cell<bool>,
    /// El diario quedó en WAL (en un sistema de ficheros sin soporte, o en solo lectura sobre
    /// un diario normal, no): el almacén lo avisa en `health`.
    wal: bool,
}

// SAFETY: `sqlite3*` no está atado al hilo que lo creó. Con `SQLITE_THREADSAFE=2` (comprobado
// en cada apertura por `comprobar_biblioteca`) SQLite admite que una conexión pase de un hilo
// a otro siempre que nunca la usen dos a la vez. `Conexion` no es `Sync` (lleva `Cell` y
// `RefCell`) y toda operación toma `&self`/`&mut self` sobre un único dueño, así que el tipo
// impide el uso simultáneo. Las `Sentencia` no son `Send` (llevan `NonNull`).
unsafe impl Send for Conexion {}

/// Texto del último error de una conexión, con el código recibido.
///
/// Por qué libre y no método: también se necesita durante la apertura, antes de que exista el
/// [`Conexion`] que se encargaría de cerrarla.
pub(super) fn error_de(
    db: *mut ffi::Sqlite3,
    codigo: c_int,
    sentencia: Option<&'static str>,
) -> ErrorSqlite {
    // SAFETY: `db` es un `sqlite3*` abierto (o el que `sqlite3_open_v2` devuelve aun al
    // fallar, que sigue siendo válido hasta cerrarlo). `sqlite3_errmsg` devuelve siempre un
    // puntero no nulo a una cadena terminada en cero, válida hasta la siguiente llamada a la
    // API sobre esta conexión; se copia aquí mismo.
    let mensaje = unsafe { CStr::from_ptr(ffi::sqlite3_errmsg(db)) }
        .to_string_lossy()
        .into_owned();
    ErrorSqlite {
        codigo,
        mensaje,
        sentencia,
    }
}

/// Error propio del envoltorio (no viene de C): `codigo` es el primario que mejor lo describe.
pub(super) fn error_propio(
    codigo: c_int,
    mensaje: impl Into<String>,
    sentencia: Option<&'static str>,
) -> ErrorSqlite {
    ErrorSqlite {
        codigo,
        mensaje: mensaje.into(),
        sentencia,
    }
}

/// Comprueba que el ejecutable trae la SQLite fijada (versión y modo de hilos).
///
/// Por qué en cada apertura: todo lo probado (opciones, formato, rendimiento) vale para la
/// SQLite adoptada y su compilación. Si un `ENGRAM_SQLITE_LIB_DIR` mal apuntado, un enlace con
/// la del sistema o una subida de versión sin repasar dejaran otra, es mejor negarse que
/// descubrirlo por un comportamiento distinto.
///
/// # Errors
///
/// [`ErrorAlmacen::Compilacion`] si la SQLite enlazada no es la versión fijada o no se compiló en
/// modo de hilos serializado.
pub fn comprobar_biblioteca() -> Result<(), ErrorAlmacen> {
    // SAFETY: dos funciones sin argumentos ni estado que devuelven enteros constantes.
    let (version, hilos) = unsafe { (ffi::sqlite3_libversion_number(), ffi::sqlite3_threadsafe()) };
    if version == VERSION_FIJADA && hilos == HILOS_FIJADOS {
        return Ok(());
    }
    Err(ErrorAlmacen::Compilacion {
        esperado: format!("versión {VERSION_FIJADA} con THREADSAFE={HILOS_FIJADOS}"),
        encontrado: format!("versión {version} con THREADSAFE={hilos}"),
    })
}

/// `engram_match_key(x)` en SQL: la clave de casado de `vocabulario` (`db.js:152`).
///
/// Las columnas que la reciben tienen afinidad de texto y su argumento se liga como texto,
/// así que no le llega otro tipo; si llegara un número se usa su forma de texto.
fn clave_de_casado_sql(args: &[ValorSql<'_>]) -> Result<Valor, String> {
    let clave = |t: &str| Ok(Valor::Texto(crate::vocabulario::clave_de_casado(t)));
    match args {
        [ValorSql::Nulo] => Ok(Valor::Nulo),
        [ValorSql::Texto(t)] => clave(t),
        [ValorSql::Entero(n)] => clave(&n.to_string()),
        [ValorSql::Real(n)] => clave(&n.to_string()),
        _ => Err("engram_match_key espera un argumento".to_string()),
    }
}

/// Crea vacío, y solo para el usuario, el fichero de una base que aún no existe: SQLite lo crearía
/// legible por todos, y el `-wal` y el `-shm` copian los permisos de la base. Si no se puede, no es
/// asunto de esta función: lo dirá SQLite al abrirla. En Windows los permisos son los de la carpeta.
#[cfg(unix)]
fn nacer_privada(ruta: &Path) {
    if !ruta.as_os_str().is_empty() && ruta != Path::new(":memory:") {
        let _ = crate::escritura_atomica::crear_privado(ruta);
    }
}

/// Véase la versión de Unix.
#[cfg(not(unix))]
fn nacer_privada(_ruta: &Path) {}

/// Abre el fichero sin configurar nada. Lo comparten [`Conexion::abrir`] y la copia en
/// caliente (cuyo destino no necesita WAL, pragmas ni funciones).
fn abrir_bruto(ruta: &Path, banderas: c_int) -> Result<NonNull<ffi::Sqlite3>, ErrorSqlite> {
    // SQLite recibe el nombre en UTF-8 en todas las plataformas: una ruta que no lo sea no
    // puede abrirse (y callar convertiría el nombre en otro fichero).
    let nombre = ruta
        .to_str()
        .and_then(|t| CString::new(t).ok())
        .ok_or_else(|| {
            error_propio(
                ffi::SQLITE_CANTOPEN,
                format!("la ruta {} no es texto UTF-8 válido", ruta.display()),
                None,
            )
        })?;
    if banderas & ffi::SQLITE_OPEN_CREATE != 0 {
        nacer_privada(ruta);
    }
    let mut db: *mut ffi::Sqlite3 = ptr::null_mut();
    // SAFETY: `nombre` es una cadena C válida y terminada en cero que vive durante la llamada;
    // `db` es una salida local; el VFS nulo pide el de por defecto.
    let codigo = unsafe { ffi::sqlite3_open_v2(nombre.as_ptr(), &mut db, banderas, ptr::null()) };
    if codigo == ffi::SQLITE_OK {
        return NonNull::new(db).ok_or_else(|| {
            error_propio(
                ffi::SQLITE_MISUSE,
                "sqlite3_open_v2 devolvió un puntero nulo",
                None,
            )
        });
    }
    // Aun fallando, SQLite deja un manejador (salvo falta de memoria) que hay que cerrar; el
    // mensaje se lee ANTES de cerrarlo.
    if db.is_null() {
        return Err(error_propio(codigo, "sin memoria al abrir la base", None));
    }
    let error = error_de(db, codigo, None);
    // SAFETY: `db` es el manejador que acaba de devolver `sqlite3_open_v2` y no se usa más.
    unsafe { ffi::sqlite3_close_v2(db) };
    Err(error)
}

impl Conexion {
    /// Abre una conexión y la deja configurada como pide la especificación §7.1: comprueba la
    /// SQLite enlazada, activa los códigos de error extendidos y el modo defensivo (protege el
    /// esquema y las sombras de FTS5), espera 3 s ante una base ocupada, WAL, `synchronous`,
    /// claves ajenas, caché de 16 MB, `trusted_schema = OFF` y registra `engram_match_key`.
    ///
    /// Todas las conexiones salen de aquí (DRY): la del demonio, las de mantenimiento y las de
    /// las pruebas, de modo que se prueba lo que de verdad corre.
    ///
    /// # Errors
    ///
    /// [`ErrorAlmacen`] si la SQLite enlazada no es la fijada, si no se puede abrir el fichero o si
    /// falla alguno de los `PRAGMA` de configuración.
    pub fn abrir(
        ruta: &Path,
        modo: ModoApertura,
        sincronizacion: Sincronizacion,
    ) -> Result<Conexion, ErrorAlmacen> {
        comprobar_biblioteca()?;
        let banderas = ffi::SQLITE_OPEN_EXRESCODE
            | match modo {
                ModoApertura::LecturaEscritura => {
                    ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE
                }
                ModoApertura::EscrituraSinDiario => ffi::SQLITE_OPEN_READWRITE,
                ModoApertura::SoloLectura => ffi::SQLITE_OPEN_READONLY,
            };
        let db = abrir_bruto(ruta, banderas)?;
        // Desde aquí el `Drop` cierra la conexión si la configuración falla.
        let mut conexion = Conexion {
            db,
            cache: RefCell::new(HashMap::new()),
            ruta: ruta.to_path_buf(),
            puntos: Cell::new(0),
            bloqueada: Cell::new(false),
            wal: false,
        };
        conexion.configurar(modo, sincronizacion)?;
        Ok(conexion)
    }

    fn configurar(
        &mut self,
        modo: ModoApertura,
        sincronizacion: Sincronizacion,
    ) -> Result<(), ErrorSqlite> {
        // SAFETY: `self.db` es un `sqlite3*` abierto y vivo.
        let codigo = unsafe { ffi::sqlite3_extended_result_codes(self.db.as_ptr(), 1) };
        self.comprobar(codigo, None)?;
        self.modo_defensivo(true)?;
        // SAFETY: igual que arriba.
        let codigo = unsafe { ffi::sqlite3_busy_timeout(self.db.as_ptr(), ESPERA_OCUPADO_MS) };
        self.comprobar(codigo, None)?;

        let diario = match modo {
            ModoApertura::LecturaEscritura => "PRAGMA journal_mode = WAL",
            // Sin fijar WAL no se cambia el diario: se mira cuál hay.
            ModoApertura::SoloLectura | ModoApertura::EscrituraSinDiario => "PRAGMA journal_mode",
        };
        let actual = self
            .preparar(diario)?
            .una(&[], |f| f.texto(0).map(str::to_owned))?;
        self.wal = actual.is_some_and(|m| m.eq_ignore_ascii_case("wal"));

        self.ejecutar(match sincronizacion {
            Sincronizacion::Completa => "PRAGMA synchronous = FULL",
            Sincronizacion::Normal => "PRAGMA synchronous = NORMAL",
        })?;
        if cfg!(target_os = "macos") {
            // En macOS `fsync` no vacía la caché del disco: sin `fullfsync` el `FULL` no
            // cumple lo que promete. SIN PROBAR (no hay macOS en el entorno de desarrollo).
            self.ejecutar("PRAGMA fullfsync = ON")?;
        }
        // Imprescindible: de él dependen las cascadas (vectores, entidades y aristas).
        self.ejecutar("PRAGMA foreign_keys = ON")?;
        // 16 MB, como better-sqlite3: el fichero sin vectores cabe entero.
        self.ejecutar("PRAGMA cache_size = -16000")?;
        // Endurecimiento: ningún disparador ni vista del esquema puede llamar funciones
        // «inseguras». Comprobado compatible con los disparadores de FTS5.
        self.ejecutar("PRAGMA trusted_schema = OFF")?;

        // `engram_match_key` es la función de usuario que el esquema de Node usa en consultas
        // (`db.js:152`); `engram_riqueza` sustituye al espejo SQL de la fórmula de riqueza
        // (`embedding-helpers.js:141`) y vive en `almacen/uso.rs`, junto a su versión en Rust.
        self.registrar_funcion(c"engram_match_key", 1, clave_de_casado_sql)?;
        self.registrar_funcion(c"engram_riqueza", 2, crate::almacen::uso::riqueza_sql)?;
        Ok(())
    }

    /// Convierte un código de resultado en `Result`: cualquier cosa distinta de `SQLITE_OK`
    /// es un error con el mensaje de la conexión.
    pub(super) fn comprobar(
        &self,
        codigo: c_int,
        sentencia: Option<&'static str>,
    ) -> Result<(), ErrorSqlite> {
        if codigo == ffi::SQLITE_OK {
            Ok(())
        } else {
            Err(self.error(codigo, sentencia))
        }
    }

    /// Error con el texto actual de la conexión.
    pub(super) fn error(&self, codigo: c_int, sentencia: Option<&'static str>) -> ErrorSqlite {
        error_de(self.db.as_ptr(), codigo, sentencia)
    }

    /// Puntero crudo para las llamadas de `sentencia.rs` y `funcion.rs`.
    pub(super) fn db(&self) -> *mut ffi::Sqlite3 {
        self.db.as_ptr()
    }

    /// Ruta del fichero con el que se abrió.
    pub fn ruta(&self) -> &Path {
        &self.ruta
    }

    /// ¿El diario quedó en WAL? Si no, el almacén lo avisa en `health`.
    pub fn wal_activo(&self) -> bool {
        self.wal
    }

    /// Espera máxima, en milisegundos, ante una base ocupada (por defecto 3.000). Lo necesitan
    /// las pruebas de `BUSY` y los lotes que prefieren fallar pronto.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si SQLite rechaza el plazo.
    pub fn fijar_espera_ocupado(&self, milisegundos: u32) -> Result<(), ErrorSqlite> {
        let ms = c_int::try_from(milisegundos).unwrap_or(c_int::MAX);
        // SAFETY: `self.db` es un `sqlite3*` abierto y vivo.
        let codigo = unsafe { ffi::sqlite3_busy_timeout(self.db.as_ptr(), ms) };
        self.comprobar(codigo, None)
    }

    /// Ejecuta SQL sin parámetros ni resultados (DDL y `PRAGMA`), varias sentencias si hace
    /// falta. Solo constantes del programa.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si el SQL contiene un cero interior o SQLite rechaza alguna de las
    /// sentencias.
    pub fn ejecutar(&self, sql: &'static str) -> Result<(), ErrorSqlite> {
        let c_sql = CString::new(sql).map_err(|_| {
            error_propio(
                ffi::SQLITE_MISUSE,
                "el SQL contiene un byte nulo",
                Some(sql),
            )
        })?;
        // SAFETY: `c_sql` es una cadena C válida durante la llamada; sin retorno ni argumento
        // ni salida de error (el mensaje se lee de la conexión).
        let codigo = unsafe {
            ffi::sqlite3_exec(
                self.db.as_ptr(),
                c_sql.as_ptr(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        self.comprobar(codigo, Some(sql))
    }

    /// Sentencia preparada de la caché (o nueva, que se guardará al soltarla). Si la misma
    /// sentencia se necesita dos veces a la vez, la caché prepara otra copia: una sentencia en
    /// uso nunca se comparte.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si la conexión está cerrada o SQLite no puede preparar el SQL.
    pub fn preparar(&self, sql: &'static str) -> Result<Sentencia<'_>, ErrorSqlite> {
        self.comprobar_libre(Some(sql))?;
        let reutilizada = self.cache.borrow_mut().get_mut(sql).and_then(Vec::pop);
        let stmt = match reutilizada {
            Some(s) => s,
            // `PERSISTENT`: la sentencia vivirá mucho (en la caché), SQLite la asigna aparte.
            None => self.preparar_crudo(sql, ffi::SQLITE_PREPARE_PERSISTENT, Some(sql))?,
        };
        Ok(Sentencia::nueva(self, stmt, Some(sql)))
    }

    /// Sentencia sin caché, para SQL que NO es una constante del programa. Excepción auditada
    /// (`pub(crate)`): solo la usan `esquema/` (nombres de las sombras, comprobados contra
    /// `sqlite_schema` y con solo letras, cifras y `_`), `huella.rs` (nombres de una lista fija)
    /// y los puntos de guardado de aquí (nombre generado por un contador). Nunca texto de un
    /// usuario.
    pub(crate) fn preparar_sin_cache(&self, sql: &str) -> Result<Sentencia<'_>, ErrorSqlite> {
        self.comprobar_libre(None)?;
        let stmt = self.preparar_crudo(sql, 0, None)?;
        Ok(Sentencia::nueva(self, stmt, None))
    }

    /// Bloquea la conexión: desde aquí toda sentencia nueva (lectura o escritura, con o sin caché)
    /// devuelve error sin tocar la base. Lo usa el dueño de una transacción que se deshizo por
    /// dentro (el `ROLLBACK TO` falló y hubo que hacer `ROLLBACK`): SQLite queda en autocommit y
    /// cualquier escritura posterior se confirmaría suelta, a trozos. Se levanta con
    /// [`Conexion::desbloquear`] al soltar la transacción.
    pub(crate) fn bloquear(&self) {
        self.bloqueada.set(true);
    }

    /// Levanta el bloqueo de [`Conexion::bloquear`]; idempotente.
    pub(crate) fn desbloquear(&self) {
        self.bloqueada.set(false);
    }

    fn comprobar_libre(&self, sentencia: Option<&'static str>) -> Result<(), ErrorSqlite> {
        if self.bloqueada.get() {
            return Err(error_propio(
                ffi::SQLITE_MISUSE,
                "la transacción quedó deshecha por un fallo interno: no admite más operaciones",
                sentencia,
            ));
        }
        Ok(())
    }

    fn preparar_crudo(
        &self,
        sql: &str,
        banderas: c_int,
        etiqueta: Option<&'static str>,
    ) -> Result<NonNull<ffi::Stmt>, ErrorSqlite> {
        let longitud = c_int::try_from(sql.len()).map_err(|_| {
            error_propio(
                ffi::SQLITE_TOOBIG,
                "el SQL excede el tamaño admitido",
                etiqueta,
            )
        })?;
        let mut stmt: *mut ffi::Stmt = ptr::null_mut();
        let mut cola: *const c_char = ptr::null();
        // SAFETY: `sql` es memoria válida de `longitud` bytes (se pasa la longitud, no hace
        // falta el cero final); `stmt` y `cola` son salidas locales. `cola`, si no es nulo,
        // apunta dentro de `sql`.
        let codigo = unsafe {
            ffi::sqlite3_prepare_v3(
                self.db.as_ptr(),
                sql.as_ptr().cast::<c_char>(),
                longitud,
                banderas,
                &mut stmt,
                &mut cola,
            )
        };
        self.comprobar(codigo, etiqueta)?;
        let stmt = NonNull::new(stmt).ok_or_else(|| {
            // SQLite devuelve OK con sentencia nula cuando el texto es solo espacios o
            // comentarios: un SQL así es un fallo del programa, no un caso a medias.
            error_propio(ffi::SQLITE_MISUSE, "sentencia vacía", etiqueta)
        })?;
        // `prepare` solo prepara la PRIMERA sentencia y devuelve el resto en `cola`: ignorarlo
        // ejecutaría media consulta sin avisar. Se permite solo espacio y `;` finales.
        let consumido = (cola as usize).wrapping_sub(sql.as_ptr() as usize);
        let resto = sql.get(consumido..).unwrap_or("");
        if !resto
            .trim_matches(|c: char| c.is_whitespace() || c == ';')
            .is_empty()
        {
            // SAFETY: `stmt` es la sentencia que acaba de preparar `sqlite3_prepare_v3` y no
            // se ha compartido con nadie.
            unsafe { ffi::sqlite3_finalize(stmt.as_ptr()) };
            return Err(error_propio(
                ffi::SQLITE_MISUSE,
                "el SQL lleva más de una sentencia; use `ejecutar` para los guiones",
                etiqueta,
            ));
        }
        Ok(stmt)
    }

    /// Devuelve una sentencia a la caché al soltarla (la llama `Sentencia::drop`). Si ya hay
    /// `MAX_INACTIVAS` de ese SQL, se finaliza.
    pub(super) fn devolver(&self, sql: &'static str, stmt: NonNull<ffi::Stmt>) {
        let mut cache = self.cache.borrow_mut();
        let libres = cache.entry(sql).or_default();
        if libres.len() < MAX_INACTIVAS {
            libres.push(stmt);
        } else {
            drop(cache);
            Self::finalizar(stmt);
        }
    }

    /// Finaliza una sentencia (libera su memoria en SQLite). El código de retorno repite el
    /// error de la última ejecución, que ya se informó: aquí no aporta nada.
    pub(super) fn finalizar(stmt: NonNull<ffi::Stmt>) {
        // SAFETY: `stmt` es una sentencia preparada que su dueño entrega por última vez; no
        // se usa después.
        unsafe { ffi::sqlite3_finalize(stmt.as_ptr()) };
    }

    /// Filas que CASAN en el último `INSERT`/`UPDATE`/`DELETE` terminado (`sqlite3_changes64`),
    /// como `changes` de better-sqlite3. Solo es fiable justo después de una de esas
    /// sentencias: otras (DDL, `SELECT`) no la ponen a cero.
    pub fn cambios(&self) -> u64 {
        // SAFETY: `self.db` es un `sqlite3*` abierto y vivo.
        let n = unsafe { ffi::sqlite3_changes64(self.db.as_ptr()) };
        u64::try_from(n).unwrap_or(0)
    }

    /// `rowid` de la última fila insertada por esta conexión.
    pub fn ultimo_id(&self) -> i64 {
        // SAFETY: `self.db` es un `sqlite3*` abierto y vivo.
        unsafe { ffi::sqlite3_last_insert_rowid(self.db.as_ptr()) }
    }

    /// ¿Hay una transacción abierta? (`!sqlite3_get_autocommit`). Lo consulta el almacén tras
    /// un `COMMIT` fallido para saber si SQLite ya deshizo por su cuenta.
    pub fn en_transaccion(&self) -> bool {
        // SAFETY: `self.db` es un `sqlite3*` abierto y vivo.
        unsafe { ffi::sqlite3_get_autocommit(self.db.as_ptr()) == 0 }
    }

    /// `PRAGMA data_version`: cambia solo cuando OTRA conexión (otro proceso, una orden de
    /// mantenimiento, un visor) ha confirmado algo; las escrituras propias no lo mueven. Es
    /// lo que dice al almacén que debe recargar la copia en memoria de los vectores.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si falla la consulta o no devuelve fila.
    pub fn version_de_datos(&self) -> Result<i64, ErrorSqlite> {
        self.preparar("PRAGMA data_version")?
            .una(&[], |f| f.entero(0))?
            .ok_or_else(|| {
                error_propio(
                    ffi::SQLITE_MISUSE,
                    "PRAGMA data_version no devolvió fila",
                    None,
                )
            })
    }

    /// Activa o desactiva el modo defensivo. SOLO para el paso de retirar `vec0` de la
    /// migración (§2.3): con él apagado se puede editar `sqlite_schema`. Se apaga en esa
    /// conexión y solo durante ese paso.
    pub(crate) fn modo_defensivo(&self, activo: bool) -> Result<(), ErrorSqlite> {
        self.configurar_bandera(ffi::SQLITE_DBCONFIG_DEFENSIVE, activo)
    }

    /// Activa o desactiva `writable_schema` (por defecto ignorado con el modo defensivo
    /// activo). Mismo uso exclusivo que [`Conexion::modo_defensivo`].
    pub(crate) fn esquema_escribible(&self, activo: bool) -> Result<(), ErrorSqlite> {
        self.configurar_bandera(ffi::SQLITE_DBCONFIG_WRITABLE_SCHEMA, activo)
    }

    fn configurar_bandera(&self, operacion: c_int, activo: bool) -> Result<(), ErrorSqlite> {
        // SAFETY: `sqlite3_db_config` es variádica; para estas dos operaciones espera
        // `(int, int*)`: el valor y un puntero (nulo aquí: no se pide el estado resultante).
        // `self.db` es un `sqlite3*` abierto y vivo.
        let codigo = unsafe {
            ffi::sqlite3_db_config(
                self.db.as_ptr(),
                operacion,
                c_int::from(activo),
                ptr::null_mut::<c_int>(),
            )
        };
        self.comprobar(codigo, None)
    }

    /// `BEGIN` del tipo dado.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si ya hay una transacción abierta, la base está ocupada o falla el `BEGIN`.
    pub fn iniciar(&self, tipo: TipoTransaccion) -> Result<(), ErrorSqlite> {
        let sql = match tipo {
            TipoTransaccion::Inmediata => "BEGIN IMMEDIATE",
            TipoTransaccion::Diferida => "BEGIN DEFERRED",
        };
        self.preparar(sql)?.ejecutar(&[]).map(|_| ())
    }

    /// `COMMIT`. Si falla (disco lleno, ocupado), la transacción puede seguir abierta: quien
    /// llama mira [`Conexion::en_transaccion`] y hace `ROLLBACK` si hace falta.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si el `COMMIT` falla (disco lleno, base ocupada o no hay transacción).
    pub fn confirmar(&self) -> Result<(), ErrorSqlite> {
        self.preparar("COMMIT")?.ejecutar(&[]).map(|_| ())
    }

    /// `ROLLBACK`.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si el `ROLLBACK` falla (por ejemplo, no hay transacción abierta).
    pub fn deshacer(&self) -> Result<(), ErrorSqlite> {
        self.preparar("ROLLBACK")?.ejecutar(&[]).map(|_| ())
    }

    /// Abre un punto de guardado con nombre generado por un contador. Sirve fuera y dentro de
    /// una transacción (fuera, abre una).
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si SQLite rechaza el `SAVEPOINT`.
    pub fn punto(&self) -> Result<PuntoGuardado, ErrorSqlite> {
        let n = self.puntos.get() + 1;
        self.preparar_sin_cache(&format!("SAVEPOINT engram_p{n}"))?
            .ejecutar(&[])?;
        self.puntos.set(n);
        Ok(PuntoGuardado(n))
    }

    /// `RELEASE`: conserva lo hecho desde el punto (y lo funde con la transacción superior).
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si el `RELEASE` falla (el punto ya no existe o la transacción se cerró).
    pub fn liberar_punto(&self, punto: PuntoGuardado) -> Result<(), ErrorSqlite> {
        self.preparar_sin_cache(&format!("RELEASE engram_p{}", punto.0))?
            .ejecutar(&[])
            .map(|_| ())
    }

    /// Deshace lo hecho desde el punto y lo cierra. `ROLLBACK TO` por sí solo deja el punto
    /// abierto en la pila (y con él, una transacción implícita si no había otra); el `RELEASE`
    /// posterior lo quita, de modo que esto equivale a «como si el punto no hubiera existido».
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si el `ROLLBACK TO` o el `RELEASE` posterior fallan (el punto ya no existe).
    pub fn volver_al_punto(&self, punto: PuntoGuardado) -> Result<(), ErrorSqlite> {
        self.preparar_sin_cache(&format!("ROLLBACK TO engram_p{}", punto.0))?
            .ejecutar(&[])?;
        self.preparar_sin_cache(&format!("RELEASE engram_p{}", punto.0))?
            .ejecutar(&[])
            .map(|_| ())
    }

    /// Punto de control del WAL (`sqlite3_wal_checkpoint_v2` sobre `main`). Devuelve las
    /// páginas del WAL y las ya trasladadas al fichero principal.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si SQLite rechaza el punto de control (base ocupada o error de disco).
    pub fn punto_de_control(&self, modo: ModoPuntoControl) -> Result<(i32, i32), ErrorSqlite> {
        let modo = match modo {
            ModoPuntoControl::Pasivo => ffi::SQLITE_CHECKPOINT_PASSIVE,
            ModoPuntoControl::Completo => ffi::SQLITE_CHECKPOINT_FULL,
            ModoPuntoControl::Reinicio => ffi::SQLITE_CHECKPOINT_RESTART,
            ModoPuntoControl::Truncar => ffi::SQLITE_CHECKPOINT_TRUNCATE,
        };
        let (mut en_wal, mut trasladadas): (c_int, c_int) = (0, 0);
        // SAFETY: `self.db` es un `sqlite3*` abierto y vivo; el nombre es una cadena C
        // literal; las dos salidas son enteros locales.
        let codigo = unsafe {
            ffi::sqlite3_wal_checkpoint_v2(
                self.db.as_ptr(),
                c"main".as_ptr(),
                modo,
                &mut en_wal,
                &mut trasladadas,
            )
        };
        self.comprobar(codigo, None)?;
        Ok((en_wal, trasladadas))
    }

    /// Copia coherente de la base a `destino` con la API de copia en caliente de SQLite
    /// (página a página, incluye lo que está en el WAL y no bloquea a los escritores en WAL).
    /// Sustituye a `VACUUM INTO` y al punto de control manual de Node.
    ///
    /// Por qué un solo `step(-1)` y no por tandas: una instantánea única es coherente por
    /// construcción; por tandas, un escritor entre tandas obliga a SQLite a reiniciar la copia.
    /// Con `BUSY`/`LOCKED` se reintenta unos instantes (no debería ocurrir en WAL).
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si el destino no se puede abrir o la copia falla, incluida una base ocupada
    /// que no se libera tras los reintentos.
    pub fn copiar_a(&self, destino: &Path) -> Result<(), ErrorSqlite> {
        let dest = abrir_bruto(
            destino,
            ffi::SQLITE_OPEN_READWRITE | ffi::SQLITE_OPEN_CREATE | ffi::SQLITE_OPEN_EXRESCODE,
        )?;
        // El destino se cierra pase lo que pase (también si la copia falla a medias).
        let _cierre = CierreCrudo(dest);

        // SAFETY: `dest` y `self.db` son `sqlite3*` abiertos y distintos; los nombres son
        // cadenas C literales. El `sqlite3_backup*` resultante se finaliza más abajo.
        let copia = unsafe {
            ffi::sqlite3_backup_init(
                dest.as_ptr(),
                c"main".as_ptr(),
                self.db.as_ptr(),
                c"main".as_ptr(),
            )
        };
        if copia.is_null() {
            // Los fallos de `backup_init` se registran en la conexión DESTINO. No hay función
            // declarada para su código extendido: se usa el genérico y el mensaje de SQLite.
            return Err(error_de(dest.as_ptr(), ffi::SQLITE_ERROR, None));
        }
        let mut resultado = ffi::SQLITE_OK;
        for intento in 0..=REINTENTOS_COPIA {
            // SAFETY: `copia` es un `sqlite3_backup*` vivo (se finaliza abajo); -1 copia todas
            // las páginas en una sola instantánea.
            let codigo = unsafe { ffi::sqlite3_backup_step(copia, -1) };
            match codigo {
                ffi::SQLITE_DONE => {
                    resultado = ffi::SQLITE_OK;
                    break;
                }
                ffi::SQLITE_BUSY | ffi::SQLITE_LOCKED if intento < REINTENTOS_COPIA => {
                    std::thread::sleep(ESPERA_COPIA);
                }
                otro => {
                    resultado = otro;
                    break;
                }
            }
        }
        let error = (resultado != ffi::SQLITE_OK).then(|| error_de(dest.as_ptr(), resultado, None));
        // SAFETY: `copia` es el `sqlite3_backup*` de arriba y no se usa después de finalizarlo.
        // Su código repite el del último `step`, que ya se trató.
        unsafe { ffi::sqlite3_backup_finish(copia) };
        error.map_or(Ok(()), Err)
    }
}

/// Cierra una conexión cruda al salir de ámbito (el destino de la copia).
struct CierreCrudo(NonNull<ffi::Sqlite3>);

impl Drop for CierreCrudo {
    fn drop(&mut self) {
        // SAFETY: el puntero lo devolvió `abrir_bruto` y nadie más lo cierra; `close_v2`
        // difiere el cierre real hasta liberar lo pendiente (aquí nada).
        unsafe { ffi::sqlite3_close_v2(self.0.as_ptr()) };
    }
}

impl Drop for Conexion {
    /// Finaliza las sentencias de la caché y cierra. El orden importa: `close_v2` con
    /// sentencias sin finalizar solo marca la conexión «zombi» y retrasa la liberación.
    fn drop(&mut self) {
        for (_, libres) in self.cache.get_mut().drain() {
            for stmt in libres {
                Self::finalizar(stmt);
            }
        }
        // SAFETY: `self.db` es el manejador que abrió `abrir_bruto`; el `Drop` es su único
        // cierre y ya no queda ninguna `Sentencia` viva (prestan `&Conexion`).
        unsafe { ffi::sqlite3_close_v2(self.db.as_ptr()) };
    }
}
