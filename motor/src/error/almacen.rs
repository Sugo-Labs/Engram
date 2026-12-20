//! Errores del almacén: SQLite adoptada, tablas sombra de `vec0`, vectores rechazados y el
//! error del almacén que los reúne.
//!
//! Familia propia porque es la frontera con la base: clasifica por código extendido (nunca por
//! texto) y decide qué fallos de migración se niegan a seguir.

use std::fmt;

use crate::almacen::sqlite::ffi;
use crate::almacen::IdMemoria;

use super::MotivoPreferencias;

/// Clase de un fallo de SQLite: lo único que el dominio necesita para decidir (reintentar,
/// traducir a un mensaje de cliente, abortar). Sale de los códigos de resultado EXTENDIDOS
/// (`ErrorSqlite::clase`), no del texto del mensaje, que es para humanos y puede cambiar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaseSqlite {
    /// `SQLITE_BUSY` o `SQLITE_LOCKED`: otra conexión tiene el cerrojo y la espera
    /// (`busy_timeout`) se agotó. Reintentable.
    Ocupado,
    /// Violación de una restricción del esquema, con cuál.
    Restriccion(TipoRestriccion),
    /// Disco lleno (`SQLITE_FULL`).
    Lleno,
    /// Escritura sobre una base de solo lectura (`SQLITE_READONLY`).
    SoloLectura,
    /// Fichero dañado o que no es una base de datos (`SQLITE_CORRUPT`, `SQLITE_NOTADB`).
    Corrupto,
    /// Cualquier otro.
    Otro,
}

/// Qué restricción se violó (códigos extendidos 2067, 787, 275, 1299 y 1555).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoRestriccion {
    /// `UNIQUE` (por ejemplo `content_hash`): el dominio la captura a propósito.
    Unica,
    /// Clave ajena (`FOREIGN KEY`).
    ClaveAjena,
    /// `CHECK`.
    Comprobacion,
    /// `NOT NULL`.
    NoNula,
    /// Clave primaria duplicada.
    ClavePrimaria,
    /// Restricción sin código extendido propio (disparador, `RAISE`...).
    Otra,
}

/// Fallo devuelto por la API de C de SQLite, con el código EXTENDIDO (la conexión los activa
/// siempre), el mensaje de SQLite y, si se conoce, la sentencia que lo produjo.
///
/// Por qué `&'static str` y no `String` para la sentencia: todo el SQL del almacén son
/// constantes del programa (la caché de sentencias solo admite `&'static str`), así que
/// citarla no cuesta una copia y el error sigue siendo `Clone`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorSqlite {
    /// Código de resultado extendido (por ejemplo 2067 = `SQLITE_CONSTRAINT_UNIQUE`).
    pub codigo: i32,
    /// Texto de `sqlite3_errmsg` (en inglés, el de SQLite).
    pub mensaje: String,
    /// Sentencia en curso, cuando se conoce y es una constante del programa.
    pub sentencia: Option<&'static str>,
}

impl ErrorSqlite {
    /// Clasifica el fallo por su código de resultado.
    pub fn clase(&self) -> ClaseSqlite {
        // Los códigos son los de la FFI, su único dueño: copiarlos como números sueltos dejaba la
        // clasificación a merced de una errata sin que la prueba de contraste con `sqlite3.h` la
        // vigilase. `ffi` es una hoja sin dependencias del crate, así que importarla desde aquí no
        // crea un ciclo con el almacén (que sí depende de este módulo).
        // Los 8 bits bajos son el código primario; el resto afina cuál (códigos extendidos).
        match self.codigo & 0xFF {
            ffi::SQLITE_BUSY | ffi::SQLITE_LOCKED => ClaseSqlite::Ocupado,
            ffi::SQLITE_FULL => ClaseSqlite::Lleno,
            ffi::SQLITE_READONLY => ClaseSqlite::SoloLectura,
            ffi::SQLITE_CORRUPT | ffi::SQLITE_NOTADB => ClaseSqlite::Corrupto,
            ffi::SQLITE_CONSTRAINT => ClaseSqlite::Restriccion(match self.codigo {
                ffi::SQLITE_CONSTRAINT_UNIQUE => TipoRestriccion::Unica,
                ffi::SQLITE_CONSTRAINT_FOREIGNKEY => TipoRestriccion::ClaveAjena,
                ffi::SQLITE_CONSTRAINT_CHECK => TipoRestriccion::Comprobacion,
                ffi::SQLITE_CONSTRAINT_NOTNULL => TipoRestriccion::NoNula,
                ffi::SQLITE_CONSTRAINT_PRIMARYKEY => TipoRestriccion::ClavePrimaria,
                _ => TipoRestriccion::Otra,
            }),
            _ => ClaseSqlite::Otro,
        }
    }
}

impl fmt::Display for ErrorSqlite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SQLite (código {}): {}", self.codigo, self.mensaje)?;
        if let Some(sql) = self.sentencia {
            write!(f, " [en: {sql}]")?;
        }
        Ok(())
    }
}

impl std::error::Error for ErrorSqlite {}

/// Fallo al decodificar las tablas sombra de `vec0` (sqlite-vec 0.1.x), con el detalle justo
/// para que el informe de la migración diga QUÉ falló.
///
/// Se reparten en dos clases (`es_forma_desconocida`): una forma que Engram no reconoce (DDL
/// distinto, versión de la extensión, sombras que faltan, claves de texto) hace que ese espacio
/// no se copie y se reembeba; cualquier otra es una incoherencia del contenido (longitudes,
/// huecos sin fila, ids repetidos, valores no finitos) y la migración se NIEGA a seguir, porque
/// retirar las `vec0` tras una lectura dudosa perdería vectores sin que nadie lo sepa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorVec0 {
    /// La tabla no tiene la forma que Engram crea (DDL, versión, sombras, tipo de clave).
    Forma(String),
    /// Una longitud de blob no cuadra con la del trozo (`campo` dice cuál).
    Longitud {
        /// Qué blob es: nombre del campo.
        campo: &'static str,
        /// Identificador del trozo.
        trozo: i64,
        /// Longitud que debía tener, en bytes.
        esperada: usize,
        /// Longitud que tenía, en bytes.
        encontrada: usize,
    },
    /// Un hueco válido de un trozo sin su fila en `_rowids`, o una fila de `_rowids` que apunta a
    /// un hueco inexistente, libre o con otro id.
    Huecos {
        /// Qué hueco o fila no cuadra.
        detalle: String,
    },
    /// El mismo id de memoria en dos huecos válidos.
    IdRepetido {
        /// Identificador de la memoria repetida.
        id: i64,
    },
    /// Un trozo declarado sin su blob de vectores.
    TrozoSinVectores {
        /// Identificador del trozo.
        trozo: i64,
    },
    /// Un componente NaN o infinito.
    NoFinito {
        /// Identificador de la memoria afectada.
        id: i64,
    },
    /// Fallo al leer las tablas sombra (SQL).
    Lectura(String),
    /// Las sombras declaran más de lo que el lector admite (filas, trozos o bytes por trozo):
    /// entrada no fiable que se corta antes de reservar memoria o desbordar una cuenta.
    Tope {
        /// Qué se pasó del tope.
        que: &'static str,
        /// El tope.
        limite: usize,
    },
}

impl ErrorVec0 {
    /// ¿Es una forma desconocida (se omite el espacio) y no una incoherencia (se aborta)?
    pub fn es_forma_desconocida(&self) -> bool {
        matches!(self, ErrorVec0::Forma(_))
    }
}

impl fmt::Display for ErrorVec0 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorVec0::Forma(d) => write!(f, "forma de vec0 no reconocida: {d}"),
            ErrorVec0::Longitud {
                campo,
                trozo,
                esperada,
                encontrada,
            } => write!(
                f,
                "trozo {trozo}: «{campo}» mide {encontrada} bytes y debía medir {esperada}"
            ),
            ErrorVec0::Huecos { detalle } => write!(f, "huecos incoherentes: {detalle}"),
            ErrorVec0::IdRepetido { id } => write!(f, "el id {id} aparece en dos huecos válidos"),
            ErrorVec0::TrozoSinVectores { trozo } => {
                write!(f, "el trozo {trozo} no tiene blob de vectores")
            }
            ErrorVec0::NoFinito { id } => {
                write!(f, "el vector del id {id} tiene un valor no finito")
            }
            ErrorVec0::Lectura(d) => write!(f, "no se pudieron leer las tablas sombra: {d}"),
            ErrorVec0::Tope { que, limite } => {
                write!(f, "{que} supera el tope de {limite} que admite el lector")
            }
        }
    }
}

impl std::error::Error for ErrorVec0 {}

/// Por qué se rechaza un vector (DA-5). Cada motivo cierra un modo de corromper el orden o el
/// recuento de los vecinos sin que nadie lo note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MotivoVector {
    /// La longitud no es la dimensión del perfil del embebedor.
    Dimension {
        /// Dimensión del perfil del embebedor.
        esperada: usize,
        /// Dimensión recibida.
        encontrada: usize,
    },
    /// Algún componente es NaN o infinito.
    NoFinito,
    /// Norma cero: la distancia coseno daría `NaN`.
    NormaNula,
    /// La norma al cuadrado desborda `f32` (componentes enormes): la distancia daría `NaN`.
    NormaDesbordada,
    /// La memoria es de un tipo que no lleva vector en ese espacio (`almacen::modelo::lleva_vector`):
    /// preferencias y relevos en ninguno, pendientes en el de lesson.
    NoEmbebible,
    /// No existe la memoria a la que pertenecería el vector.
    SinMemoria,
}

impl fmt::Display for MotivoVector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MotivoVector::Dimension {
                esperada,
                encontrada,
            } => write!(f, "tiene {encontrada} componentes y debía tener {esperada}"),
            MotivoVector::NoFinito => write!(f, "tiene un componente no finito"),
            MotivoVector::NormaNula => write!(f, "tiene norma cero"),
            MotivoVector::NormaDesbordada => write!(f, "su norma desborda f32"),
            MotivoVector::NoEmbebible => write!(
                f,
                "la memoria es de un tipo que no lleva vector en ese espacio"
            ),
            MotivoVector::SinMemoria => write!(f, "la memoria no existe"),
        }
    }
}

/// Por qué falla una operación del registro de capas (`almacen::capas`). Los textos que vienen de
/// fuera (nombres, patrones) se guardan ya recortados (`almacen::capas` es quien los acota) para
/// que el error no arrastre una entrada hostil entera.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MotivoCapas {
    /// El nombre no cumple `[a-z0-9-]{1,32}` o es el reservado de la capa base.
    NombreInvalido {
        /// Nombre rechazado (recortado).
        nombre: String,
        /// Qué regla incumple.
        detalle: &'static str,
    },
    /// El «cuándo cargarla» no es una línea no vacía de a lo sumo el máximo.
    CuandoInvalido {
        /// Qué regla incumple.
        detalle: &'static str,
    },
    /// Un patrón de fichero no cumple las reglas de [`almacen::capas`](crate::almacen::capas).
    PatronInvalido {
        /// Patrón rechazado (recortado).
        patron: String,
        /// Qué regla incumple.
        detalle: &'static str,
    },
    /// Una capa admite como mucho `maximo` patrones.
    DemasiadosPatrones {
        /// Tope.
        maximo: usize,
        /// Cuántos se pasaron.
        recibidos: usize,
    },
    /// Ya existe una capa con ese nombre.
    Existe {
        /// Nombre de la capa.
        nombre: String,
    },
    /// No existe ninguna capa con ese nombre.
    NoExiste {
        /// Nombre de la capa.
        nombre: String,
    },
    /// No se puede retirar: aún hay preferencias que apuntan a ella.
    EnUso {
        /// Nombre de la capa.
        nombre: String,
        /// Preferencias que la usan.
        preferencias: u64,
    },
    /// Retocar sin pedir ningún cambio.
    SinCambios,
    /// La fila guardada de una capa no se puede interpretar (la base es entrada no fiable).
    FilaCorrupta {
        /// Nombre de la capa (recortado).
        nombre: String,
        /// Qué no se pudo leer.
        detalle: String,
    },
    /// Un patrón válido no se pudo traducir a expresión regular.
    PatronNoCompila {
        /// Patrón (recortado).
        patron: String,
        /// Texto del motor de expresiones regulares.
        detalle: String,
    },
    /// Comparar un patrón con una ruta agotó el presupuesto de pasos: no se pudo decidir.
    LimiteDePasos {
        /// Patrón (recortado).
        patron: String,
        /// Pasos que se permitían.
        limite: u64,
    },
}

impl fmt::Display for MotivoCapas {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MotivoCapas::NombreInvalido { nombre, detalle } => {
                write!(f, "nombre de capa «{nombre}» inválido: {detalle}")
            }
            MotivoCapas::CuandoInvalido { detalle } => {
                write!(f, "el «cuándo» de la capa es inválido: {detalle}")
            }
            MotivoCapas::PatronInvalido { patron, detalle } => {
                write!(f, "patrón de fichero «{patron}» inválido: {detalle}")
            }
            MotivoCapas::DemasiadosPatrones { maximo, recibidos } => write!(
                f,
                "una capa admite como mucho {maximo} patrones de fichero y se pasaron {recibidos}"
            ),
            MotivoCapas::Existe { nombre } => write!(f, "la capa «{nombre}» ya existe"),
            MotivoCapas::NoExiste { nombre } => write!(f, "la capa «{nombre}» no existe"),
            MotivoCapas::EnUso {
                nombre,
                preferencias,
            } => write!(
                f,
                "la capa «{nombre}» no se puede retirar: {preferencias} preferencias siguen en ella"
            ),
            MotivoCapas::SinCambios => write!(f, "retocar una capa exige cambiar algo"),
            MotivoCapas::FilaCorrupta { nombre, detalle } => {
                write!(
                    f,
                    "la capa «{nombre}» guardada en la base es ilegible: {detalle}"
                )
            }
            MotivoCapas::PatronNoCompila { patron, detalle } => {
                write!(f, "el patrón «{patron}» no se pudo traducir: {detalle}")
            }
            MotivoCapas::LimiteDePasos { patron, limite } => write!(
                f,
                "comparar el patrón «{patron}» agotó el límite de {limite} pasos"
            ),
        }
    }
}

/// Por qué falla una operación de las marcas de hook (`almacen::marcas`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MotivoMarcas {
    /// Un campo viene vacío o pasa de su tope (lo envía un hook: no es de fiar).
    CampoFueraDeRango {
        /// Qué campo es (`sesion`, `agente`, `marca`, `valor`).
        campo: &'static str,
        /// Longitud mínima en caracteres.
        minimo: usize,
        /// Longitud máxima en caracteres.
        maximo: usize,
        /// Longitud recibida, en caracteres.
        longitud: usize,
    },
    /// El identificador de un peón es la palabra reservada del agente principal.
    AgenteReservado,
}

impl fmt::Display for MotivoMarcas {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MotivoMarcas::CampoFueraDeRango {
                campo,
                minimo,
                maximo,
                longitud,
            } => write!(
                f,
                "el campo «{campo}» de la marca debe tener entre {minimo} y {maximo} caracteres \
                 y tiene {longitud}"
            ),
            MotivoMarcas::AgenteReservado => write!(
                f,
                "el identificador de un peón no puede ser la palabra reservada del agente principal"
            ),
        }
    }
}

/// Fallo del almacén. Hoy cubre la apertura, el envoltorio de SQLite, el esquema con sus
/// migraciones y la migración desde sqlite-vec; las variantes de las operaciones se añaden con
/// su paso del plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorAlmacen {
    /// Fallo de la API de SQLite.
    Sqlite(ErrorSqlite),
    /// El ejecutable trae una SQLite distinta de la fijada (versión u opción de hilos):
    /// se comprueba al abrir porque todo lo probado vale solo para esa compilación.
    Compilacion {
        /// Versión y opciones fijadas.
        esperado: String,
        /// Versión y opciones que trae el ejecutable.
        encontrado: String,
    },
    /// El fichero tiene un esquema MÁS NUEVO que el que este ejecutable conoce (lo dejó una
    /// versión posterior de Engram): no se escribe nada, porque tocar un esquema desconocido
    /// podría corromper lo que esa versión guardó (DA-10).
    EsquemaFuturo {
        /// Versión de esquema que trae el fichero.
        version: i64,
        /// Última versión que este ejecutable conoce.
        maxima: u32,
    },
    /// El fichero es una base SQLite con tablas pero sin `memories`: no es de Engram. Node
    /// crearía sus tablas dentro de cualquier SQLite; aquí nos negamos a ensuciar una base
    /// ajena (DA-10). `ruta` es texto para que el error siga siendo `Clone` y comparable.
    NoEsEngram {
        /// Ruta de la base.
        ruta: String,
    },
    /// Un paso de una migración numerada falló o dejó el esquema en un estado inesperado; la
    /// migración se deshizo entera (cada una es una sola transacción).
    Migracion {
        /// Paso que falló.
        paso: String,
        /// Qué falló o qué estado inesperado dejó.
        detalle: String,
    },
    /// Las tablas sombra de una `vec0` están incoherentes (no solo desconocidas): la migración
    /// se deshace y no retira nada. `espacio` es `trigger` o `lesson`.
    Vec0 {
        /// `trigger` o `lesson`.
        espacio: String,
        /// Incoherencia encontrada.
        causa: ErrorVec0,
    },
    /// Un vector (o una consulta) no es admisible en el índice de vectores (DA-5): se rechaza al
    /// escribir con un error tipado en vez de dejarlo entrar y romper el orden de los vecinos
    /// con distancias `NaN`. `espacio` es `trigger` o `lesson`; `id` va vacío en una consulta.
    Vector {
        /// `trigger` o `lesson`.
        espacio: String,
        /// Memoria afectada; `None` si el vector es de una consulta.
        id: Option<IdMemoria>,
        /// Por qué no es admisible.
        motivo: MotivoVector,
    },
    /// Fallo de entrada/salida del sistema de ficheros (copia previa, informe) con la operación
    /// y la ruta; el detalle es el texto del sistema.
    Io {
        /// Operación que se intentaba.
        operacion: String,
        /// Ruta afectada.
        ruta: String,
        /// Texto del sistema operativo (solo para mostrar).
        detalle: String,
    },
    /// Una regla de dominio de las operaciones del almacén no se cumple (campo obligatorio vacío,
    /// rango, tope de longitud, memoria inexistente...). `mensaje` es el texto que Node lanzaba
    /// en ese mismo caso (`SparkStore.js`), porque llega tal cual al cliente.
    Regla {
        /// Texto que llega tal cual al cliente.
        mensaje: String,
    },
    /// Fallo del registro de capas de preferencias.
    Capas {
        /// Qué regla se incumple.
        motivo: MotivoCapas,
    },
    /// Fallo de las marcas de hook.
    Marcas {
        /// Qué regla se incumple.
        motivo: MotivoMarcas,
    },
    /// Fallo del conjunto de preferencias (plan, simulación, aplicación, historial).
    Preferencias {
        /// Qué regla se incumple.
        motivo: MotivoPreferencias,
    },
    /// El perfil del embebedor activo no es el sellado en el corpus y `ENGRAM_EMBEDDER_STRICT=1`
    /// pide negarse a abrir en vez de avisar (`ensureEmbedderProfile`). `diferencias` son las
    /// líneas `clave: corpus=… vs activo=…`.
    PerfilIncompatible {
        /// Una línea `clave: corpus=... vs activo=...` por cada diferencia.
        diferencias: Vec<String>,
    },
}

impl fmt::Display for ErrorAlmacen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorAlmacen::Sqlite(e) => write!(f, "{e}"),
            ErrorAlmacen::Compilacion {
                esperado,
                encontrado,
            } => write!(
                f,
                "la SQLite enlazada no es la fijada: se esperaba {esperado} y hay {encontrado}"
            ),
            ErrorAlmacen::EsquemaFuturo { version, maxima } => write!(
                f,
                "el esquema del fichero (versión {version}) es más nuevo que el que conoce este \
                 ejecutable (hasta la {maxima}): actualiza Engram antes de abrirlo"
            ),
            ErrorAlmacen::NoEsEngram { ruta } => write!(
                f,
                "el fichero {ruta} es una base SQLite que no es de Engram (no tiene la tabla \
                 `memories`): no se modifica"
            ),
            ErrorAlmacen::Migracion { paso, detalle } => {
                write!(f, "migración del esquema, paso «{paso}»: {detalle}")
            }
            ErrorAlmacen::Vec0 { espacio, causa } => write!(
                f,
                "vectores de {espacio} (sqlite-vec) ilegibles, no se migra nada: {causa}"
            ),
            ErrorAlmacen::Vector {
                espacio,
                id,
                motivo,
            } => match id {
                Some(id) => write!(
                    f,
                    "vector de {espacio} de la memoria {id} rechazado: {motivo}"
                ),
                None => write!(f, "consulta de {espacio} rechazada: {motivo}"),
            },
            ErrorAlmacen::Io {
                operacion,
                ruta,
                detalle,
            } => write!(f, "{operacion} {ruta}: {detalle}"),
            ErrorAlmacen::Regla { mensaje } => write!(f, "{mensaje}"),
            ErrorAlmacen::Capas { motivo } => write!(f, "{motivo}"),
            ErrorAlmacen::Marcas { motivo } => write!(f, "{motivo}"),
            ErrorAlmacen::Preferencias { motivo } => write!(f, "{motivo}"),
            ErrorAlmacen::PerfilIncompatible { diferencias } => write!(
                f,
                "{}",
                crate::almacen::meta::texto_de_incompatibilidad(diferencias)
            ),
        }
    }
}

impl ErrorAlmacen {
    /// Texto para el CLIENTE de una herramienta (la respuesta MCP): el de SQLite a secas
    /// (`sqlite3_errmsg`, lo que veía el cliente de Node) en un fallo de SQLite; el `Display`
    /// completo en lo demás. El código y la sentencia del `Display` sirven al registro, no al
    /// cliente, y no deben salir del proceso.
    pub fn mensaje_cliente(&self) -> String {
        match self {
            ErrorAlmacen::Sqlite(e) => e.mensaje.clone(),
            otro => otro.to_string(),
        }
    }

    /// Si el fallo es una violación de `UNIQUE` (por ejemplo `content_hash` repetido). Es la única
    /// clase de error que algunas operaciones convierten a propósito en un resultado de dominio
    /// («duplicado»); cualquier otro (disco lleno, E/S, base ocupada) debe propagarse.
    pub fn es_violacion_unica(&self) -> bool {
        matches!(
            self,
            ErrorAlmacen::Sqlite(e)
                if e.clase() == ClaseSqlite::Restriccion(TipoRestriccion::Unica)
        )
    }

    /// Error de regla de dominio con el texto que Node lanzaba en ese caso.
    pub fn regla(mensaje: impl Into<String>) -> ErrorAlmacen {
        ErrorAlmacen::Regla {
            mensaje: mensaje.into(),
        }
    }
}

impl std::error::Error for ErrorAlmacen {}

impl From<ErrorSqlite> for ErrorAlmacen {
    fn from(e: ErrorSqlite) -> Self {
        ErrorAlmacen::Sqlite(e)
    }
}
