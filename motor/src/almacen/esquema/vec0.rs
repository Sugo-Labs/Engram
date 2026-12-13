//! Decodificador de las tablas sombra de `vec0` (sqlite-vec 0.1.x) con SQL normal, SIN cargar la
//! extensión (especificación §2.1 y §2.2).
//!
//! Por qué se puede: la tabla virtual `vec0` guarda sus datos en 4 tablas ordinarias (`_info`,
//! `_chunks`, `_rowids` y `_vector_chunks00`) y SQLite aplica el WAL por su cuenta, así que un
//! `SELECT` sobre ellas funciona sin el módulo (solo falla el `SELECT` sobre la tabla virtual).
//! No hace falta, pues, el lector propio del formato de fichero del estudio previo.
//!
//! Formato (comprobado sobre bases creadas por el `openDatabase` real de Node, sqlite-vec 0.1.9):
//! - `_chunks(chunk_id, size, validity, rowids)`: por trozo, `size` huecos (1.024 en Engram);
//!   `validity` es un mapa de bits (el hueco `i` es el bit `i % 8` del byte `i / 8`, el menos
//!   significativo primero) y `rowids` un `i64` little-endian por hueco.
//! - `_vector_chunks00(rowid, vectors)`: cuidado, `rowid` es una COLUMNA declarada sin tipo (con
//!   su propio autoíndice), no el `rowid` interno; vale el `chunk_id`. `vectors` mide
//!   `size × dimensión × 4` bytes (`f32` little-endian, hueco tras hueco).
//! - `_rowids(rowid, id, chunk_id, chunk_offset)`: con clave entera, `rowid` es el id de la
//!   memoria y `id` va NULL; apunta al hueco (trozo y desplazamiento) donde vive su vector.
//! - Los huecos liberados quedan con validez 0 y `rowid` 0 y NO se reutilizan.
//!
//! Qué se rechaza (y cómo): una FORMA desconocida ([`ErrorVec0::Forma`]: DDL distinto del de
//! Engram, serie de la extensión que no es la 0.1, sombra ausente, claves de texto) hace que el
//! llamador omita ese espacio y reembeba; una INCOHERENCIA del contenido (longitudes, huecos y
//! filas que no se corresponden en los dos sentidos, ids repetidos, valores no finitos) aborta,
//! porque seguir y retirar las `vec0` perdería vectores sin avisar.
//!
//! Memoria: cada trozo de 4 MiB se lee y se suelta de uno en uno (el blob lo entrega una función
//! de lectura, no se acumulan).
//!
//! Puerta pública: [`decodificar`], [`dimension_de_ddl`], `leer`, `Sombras` con
//! `SOMBRAS_TRIGGER` y `SOMBRAS_LESSON`, [`Trozo`], [`FilaRowids`] y [`LecturaVec0`].

use std::collections::{HashMap, HashSet};

use super::existe_tabla;
use super::huella::normalizar_sql;
use crate::almacen::sqlite::{Conexion, Valor};
use crate::error::ErrorVec0;

/// Serie de sqlite-vec cuyo formato de sombras se conoce (0.1.x). Una `CREATE_VERSION` de otra
/// serie podría guardar los vectores de otra forma: no se lee.
const SERIE_ACEPTADA: &str = "v0.1.";

// Topes del lector (auditoría 09/12, M4-16). Las sombras son entrada no fiable (un fichero ajeno o
// dañado): sin tope, un `size` o una dimensión absurdos desbordaban `tam * dimension * 4` (pánico
// con `overflow-checks`) y un `_rowids` enorme se cargaba entero en memoria. Los valores dejan un
// margen amplio sobre lo que crea Engram (1.024 huecos por trozo, 1.024 dimensiones, miles de
// vectores), así que ningún corpus real los roza.

/// Dimensión máxima de una `vec0`: la misma que admite sqlite-vec (`SQLITE_VEC_VEC0_MAX_DIMENSIONS`).
/// Una mayor no la pudo crear sqlite-vec: es una forma desconocida.
const MAX_DIMENSION: usize = 8192;
/// Huecos máximos por trozo (Engram usa el `chunk_size` por defecto de sqlite-vec, 1.024).
const MAX_HUECOS_POR_TROZO: usize = 65_536;
/// Filas máximas de `_rowids` (vectores) y de `_chunks` (trozos) por espacio.
const MAX_FILAS: usize = 1_000_000;
/// `LIMIT` que se pide a SQLite: una fila más que el tope, para distinguir «justo el tope» de
/// «se pasa» sin leer el resto.
const LIMITE_SQL: i64 = MAX_FILAS as i64 + 1;

/// Sentencias de lectura de las sombras de UNA `vec0`. Todas son constantes (la caché de
/// sentencias no admite otra cosa); la macro las compone con `concat!` para no repetir los
/// nombres a mano en cada espacio.
pub(super) struct Sombras {
    /// Nombre de la tabla virtual.
    pub(super) vec0: &'static str,
    info: &'static str,
    trozos: &'static str,
    bloque: &'static str,
    filas: &'static str,
    /// Nombres de las cuatro sombras, en el orden en que se leen.
    pub(super) nombres: [&'static str; 4],
}

macro_rules! sombras {
    ($t:literal) => {
        Sombras {
            vec0: $t,
            info: concat!("SELECT key, value FROM ", $t, "_info"),
            trozos: concat!(
                "SELECT chunk_id, size, validity, rowids FROM ",
                $t,
                "_chunks ORDER BY chunk_id LIMIT ?1"
            ),
            // Una fila por llamada: así solo hay un trozo de 4 MiB en memoria a la vez.
            bloque: concat!(
                "SELECT vectors FROM ",
                $t,
                "_vector_chunks00 WHERE \"rowid\" = ?1"
            ),
            filas: concat!(
                "SELECT rowid, id, chunk_id, chunk_offset FROM ",
                $t,
                "_rowids ORDER BY rowid LIMIT ?1"
            ),
            nombres: [
                concat!($t, "_info"),
                concat!($t, "_chunks"),
                concat!($t, "_rowids"),
                concat!($t, "_vector_chunks00"),
            ],
        }
    };
}

/// Sombras de `memories_vec` (espacio del trigger, `db.js:342-368`).
pub(super) const SOMBRAS_TRIGGER: Sombras = sombras!("memories_vec");
/// Sombras de `memories_lesson_vec` (espacio de la lesson, vector dual M4).
pub(super) const SOMBRAS_LESSON: Sombras = sombras!("memories_lesson_vec");

/// Una fila de `_chunks`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trozo {
    /// `chunk_id`.
    pub id: i64,
    /// Número de huecos (`size`).
    pub tam: i64,
    /// Mapa de bits de huecos válidos (`size / 8` bytes).
    pub validez: Vec<u8>,
    /// `i64` little-endian por hueco (`size × 8` bytes).
    pub rowids: Vec<u8>,
}

/// Una fila de `_rowids`: dónde vive el vector de la memoria `rowid`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilaRowids {
    /// Id de la memoria.
    pub rowid: i64,
    /// `chunk_id` del trozo.
    pub trozo: i64,
    /// Hueco dentro del trozo (`chunk_offset`).
    pub desplazamiento: i64,
}

/// Lo que devuelve `leer`.
#[derive(Debug, Clone, PartialEq)]
pub struct LecturaVec0 {
    /// Dimensión declarada en el DDL.
    pub dimension: usize,
    /// `(id de memoria, vector)` por orden de id.
    pub vectores: Vec<(i64, Vec<f32>)>,
}

/// Dimensión declarada por el DDL de la tabla virtual, que debe ser EXACTAMENTE el de Engram
/// (`memory_id INTEGER PRIMARY KEY, embedding FLOAT[N] distance_metric=cosine`, `db.js:342`).
///
/// Por qué exacto y no tolerante: cualquier otra forma (columnas de metadatos, particiones o
/// auxiliares, otro tipo de elemento, otra métrica, `chunk_size`) cambia el significado de los
/// bytes de las sombras o de la distancia, y copiarlos como si fueran los de Engram daría un
/// recall corrupto sin aviso. Se compara con el SQL normalizado (Node lo guarda con sangría).
///
/// # Errors
///
/// [`ErrorVec0::Forma`] si el DDL no es exactamente el de Engram o la dimensión no es válida.
pub fn dimension_de_ddl(sql: &str, tabla: &str) -> Result<usize, ErrorVec0> {
    let normal = normalizar_sql(sql);
    let prefijo = format!(
        "CREATE VIRTUAL TABLE {tabla} USING vec0(memory_id INTEGER PRIMARY KEY,embedding FLOAT["
    );
    let resto = normal
        .strip_prefix(&prefijo)
        .and_then(|r| r.strip_suffix("] distance_metric=cosine)"))
        .ok_or_else(|| ErrorVec0::Forma(format!("el DDL de {tabla} no es el de Engram")))?;
    match resto.parse::<usize>() {
        Ok(n) if n > 0 && n <= MAX_DIMENSION && resto.bytes().all(|b| b.is_ascii_digit()) => Ok(n),
        _ => Err(ErrorVec0::Forma(format!(
            "dimensión ilegible en el DDL de {tabla}"
        ))),
    }
}

/// `_info` debe declarar una `CREATE_VERSION` de la serie 0.1: las sombras de otras series no
/// tienen por qué guardar los vectores igual.
fn comprobar_info(filas: &[(String, Valor)]) -> Result<(), ErrorVec0> {
    let version = filas.iter().find_map(|(k, v)| match (k.as_str(), v) {
        ("CREATE_VERSION", Valor::Texto(t)) => Some(t.as_str()),
        _ => None,
    });
    match version {
        Some(v) if v.starts_with(SERIE_ACEPTADA) => Ok(()),
        Some(v) => Err(ErrorVec0::Forma(format!(
            "sqlite-vec {v}: solo se conoce la serie {SERIE_ACEPTADA}x"
        ))),
        None => Err(ErrorVec0::Forma("_info sin CREATE_VERSION".to_owned())),
    }
}

/// Decodifica los vectores de una `vec0` a partir de sus trozos y de sus filas de `_rowids`;
/// `leer_bloque(chunk_id)` entrega el blob `vectors` de un trozo (o `None` si no existe) y se
/// llama UNA vez por trozo con huecos válidos, para no tener más de un trozo en memoria.
///
/// Comprobaciones (cada una cierra un modo de leer basura en silencio):
/// - longitudes de `validity` (`size / 8`), `rowids` (`size × 8`) y `vectors`
///   (`size × dimensión × 4`);
/// - correspondencia en los DOS sentidos entre huecos válidos y filas de `_rowids` (mismo id);
/// - ids no repetidos;
/// - todos los componentes finitos;
/// - topes de dimensión y de huecos por trozo, y cuentas de bytes comprobadas (M4-16).
///
/// La salida va ordenada por id y es bit a bit lo que guardó sqlite-vec.
///
/// # Errors
///
/// [`ErrorVec0`] si una longitud no cuadra, `validity` y `_rowids` no se corresponden, hay ids
/// repetidos o componentes no finitos, se superan los topes de dimensión o de huecos, o falla
/// `leer_bloque`.
pub fn decodificar(
    trozos: &[Trozo],
    filas: &[FilaRowids],
    dimension: usize,
    mut leer_bloque: impl FnMut(i64) -> Result<Option<Vec<u8>>, ErrorVec0>,
) -> Result<Vec<(i64, Vec<f32>)>, ErrorVec0> {
    if dimension == 0 {
        return Err(ErrorVec0::Forma("dimensión cero".to_owned()));
    }
    if dimension > MAX_DIMENSION {
        return Err(ErrorVec0::Tope {
            que: "la dimensión",
            limite: MAX_DIMENSION,
        });
    }
    // (trozo, hueco) -> id según `_rowids`. Una pareja repetida sería dos memorias en un hueco.
    let mut por_hueco: HashMap<(i64, i64), i64> = HashMap::with_capacity(filas.len());
    for f in filas {
        if por_hueco
            .insert((f.trozo, f.desplazamiento), f.rowid)
            .is_some()
        {
            return Err(ErrorVec0::Huecos {
                detalle: format!(
                    "dos filas de _rowids apuntan al hueco {} del trozo {}",
                    f.desplazamiento, f.trozo
                ),
            });
        }
    }

    let mut ids = HashSet::with_capacity(filas.len());
    let mut salida = Vec::with_capacity(filas.len());
    let mut validos = 0usize;
    for t in trozos {
        let tam = usize::try_from(t.tam)
            .ok()
            .filter(|n| *n > 0 && n % 8 == 0)
            .ok_or_else(|| ErrorVec0::Longitud {
                campo: "size",
                trozo: t.id,
                esperada: 8,
                encontrada: usize::try_from(t.tam).unwrap_or(0),
            })?;
        if tam > MAX_HUECOS_POR_TROZO {
            return Err(ErrorVec0::Tope {
                que: "los huecos de un trozo",
                limite: MAX_HUECOS_POR_TROZO,
            });
        }
        // Con los dos topes las cuentas caben de sobra en `usize`; `checked_mul` cubre igual un
        // `usize` de 32 bits.
        let bytes_vectores = tam
            .checked_mul(dimension)
            .and_then(|n| n.checked_mul(4))
            .ok_or(ErrorVec0::Tope {
                que: "los bytes de un trozo",
                limite: usize::MAX,
            })?;
        comprobar_longitud("validity", t.id, tam / 8, t.validez.len())?;
        comprobar_longitud("rowids", t.id, tam * 8, t.rowids.len())?;
        // Sin huecos válidos no hay nada que leer: no se paga el trozo de 4 MiB.
        if !t.validez.iter().any(|b| *b != 0) {
            continue;
        }
        let bloque = leer_bloque(t.id)?.ok_or(ErrorVec0::TrozoSinVectores { trozo: t.id })?;
        comprobar_longitud("vectors", t.id, bytes_vectores, bloque.len())?;
        for hueco in 0..tam {
            if t.validez[hueco / 8] >> (hueco % 8) & 1 == 0 {
                continue;
            }
            validos += 1;
            let id = i64::from_le_bytes(leer_8(&t.rowids, hueco * 8));
            if por_hueco.get(&(t.id, hueco as i64)) != Some(&id) {
                return Err(ErrorVec0::Huecos {
                    detalle: format!(
                        "el hueco {hueco} del trozo {} (id {id}) no tiene su fila en _rowids",
                        t.id
                    ),
                });
            }
            if !ids.insert(id) {
                return Err(ErrorVec0::IdRepetido { id });
            }
            let inicio = hueco * dimension * 4;
            // `as_chunks`: trozos de 4 bytes sin resto posible (la longitud es múltiplo de 4).
            let (palabras, _) = bloque[inicio..inicio + dimension * 4].as_chunks::<4>();
            let vector: Vec<f32> = palabras.iter().map(|b| f32::from_le_bytes(*b)).collect();
            if vector.iter().any(|x| !x.is_finite()) {
                return Err(ErrorVec0::NoFinito { id });
            }
            salida.push((id, vector));
        }
    }
    // Cada hueco válido casó con una fila distinta: si sobran filas apuntan a huecos libres o
    // a trozos que no existen.
    if validos != filas.len() {
        return Err(ErrorVec0::Huecos {
            detalle: format!(
                "{validos} huecos válidos frente a {} filas de _rowids",
                filas.len()
            ),
        });
    }
    salida.sort_by_key(|(id, _)| *id);
    Ok(salida)
}

fn comprobar_longitud(
    campo: &'static str,
    trozo: i64,
    esperada: usize,
    encontrada: usize,
) -> Result<(), ErrorVec0> {
    if esperada == encontrada {
        Ok(())
    } else {
        Err(ErrorVec0::Longitud {
            campo,
            trozo,
            esperada,
            encontrada,
        })
    }
}

/// Error de tope si una lectura acotada con [`LIMITE_SQL`] trajo más de [`MAX_FILAS`] filas.
fn dentro_del_tope(que: &'static str, leidas: usize) -> Result<(), ErrorVec0> {
    if leidas > MAX_FILAS {
        Err(ErrorVec0::Tope {
            que,
            limite: MAX_FILAS,
        })
    } else {
        Ok(())
    }
}

/// Ocho bytes desde `inicio` (la longitud ya está comprobada por el llamador).
fn leer_8(datos: &[u8], inicio: usize) -> [u8; 8] {
    let mut b = [0u8; 8];
    b.copy_from_slice(&datos[inicio..inicio + 8]);
    b
}

/// Comprueba SIN leer filas que la `vec0` tiene la forma de Engram (DDL exacto, las cuatro
/// sombras y `_info` de la serie aceptada) y devuelve su dimensión declarada. Es lo barato de
/// [`leer`] y su único dueño: quien solo necesita saber si un espacio es copiable (la absorción
/// decide con esto qué `vec0` se conservan, sin decodificar los vectores) llama a esta.
pub(super) fn validar_forma(c: &Conexion, s: &Sombras, ddl: &str) -> Result<usize, ErrorVec0> {
    let sql = |e: crate::error::ErrorSqlite| ErrorVec0::Lectura(e.to_string());
    let dimension = dimension_de_ddl(ddl, s.vec0)?;
    for nombre in s.nombres {
        let existe = existe_tabla(c, nombre).map_err(|e| ErrorVec0::Lectura(e.to_string()))?;
        if !existe {
            return Err(ErrorVec0::Forma(format!("falta la tabla sombra {nombre}")));
        }
    }
    let info = c
        .preparar(s.info)
        .and_then(|mut st| {
            st.filas(&[], |f| {
                let clave = f.texto(0).map(str::to_owned)?;
                Ok((clave, f.valor(1)?))
            })
        })
        .map_err(sql)?;
    comprobar_info(&info)?;
    Ok(dimension)
}

/// Lee una `vec0` entera con SQL normal: DDL (dimensión), `_info` (serie), `_chunks`,
/// `_rowids` y los blobs trozo a trozo, y los decodifica. `ddl` es el `sql` de la tabla
/// virtual en `sqlite_schema`. El mismo camino sirve a la migración, a la absorción y al modo de
/// solo lectura sobre un fichero de Node (decisión 1 del dueño).
pub(super) fn leer(c: &Conexion, s: &Sombras, ddl: &str) -> Result<LecturaVec0, ErrorVec0> {
    let sql = |e: crate::error::ErrorSqlite| ErrorVec0::Lectura(e.to_string());
    let dimension = validar_forma(c, s, ddl)?;

    let trozos = c
        .preparar(s.trozos)
        .and_then(|mut st| {
            st.filas(&[&LIMITE_SQL], |f| {
                Ok(Trozo {
                    id: f.entero(0)?,
                    tam: f.entero(1)?,
                    validez: f.bytes(2)?.to_vec(),
                    rowids: f.bytes(3)?.to_vec(),
                })
            })
        })
        .map_err(sql)?;
    dentro_del_tope("los trozos de _chunks", trozos.len())?;
    // `id` NULL en todas: con clave entera el `rowid` ES la memoria. Un `id` con valor es una
    // tabla con claves de texto, que Engram no crea.
    let mut con_clave_de_texto = false;
    let filas = c
        .preparar(s.filas)
        .and_then(|mut st| {
            st.filas(&[&LIMITE_SQL], |f| {
                con_clave_de_texto |= !f.es_nulo(1)?;
                Ok(FilaRowids {
                    rowid: f.entero(0)?,
                    trozo: f.entero(2)?,
                    desplazamiento: f.entero(3)?,
                })
            })
        })
        .map_err(sql)?;
    dentro_del_tope("las filas de _rowids", filas.len())?;
    if con_clave_de_texto {
        return Err(ErrorVec0::Forma(format!(
            "{}_rowids con claves de texto",
            s.vec0
        )));
    }
    let vectores = decodificar(&trozos, &filas, dimension, |id| {
        c.preparar(s.bloque)
            .and_then(|mut st| st.una(&[&id], |f| f.bytes(0).map(<[u8]>::to_vec)))
            .map_err(|e| ErrorVec0::Lectura(e.to_string()))
    })?;
    Ok(LecturaVec0 {
        dimension,
        vectores,
    })
}
