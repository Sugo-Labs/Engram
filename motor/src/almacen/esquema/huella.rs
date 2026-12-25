//! Huellas para VERIFICAR un almacén: recuento y SHA-256 por tabla de datos, esquema normalizado
//! y huella del esquema, y contadores de `AUTOINCREMENT`.
//!
//! Una sola implementación (DRY) para tres usos: comprobar que una migración no ha tocado los
//! datos (antes y después), la orden `engram almacen verificar` y el diferencial contra Node
//! (cuyo generador, `tests/datos/gen_esquema.mjs`, calcula las mismas huellas con la misma
//! codificación y es el árbitro de las pruebas).
//!
//! Codificación canónica de una fila (el tipo importa: `5` y `5.0` y `'5'` son filas distintas):
//! `rowid` como `i64` LE y, por cada columna, una etiqueta y su valor: `0` nulo (sin valor), `1`
//! entero (`i64` LE), `2` real (bits del `f64` LE), `3` texto (`u64` LE de longitud + bytes
//! UTF-8), `4` blob (`u64` LE de longitud + bytes). SHA-256 de todas las filas por orden de
//! `rowid`. Se incluye el `rowid` porque tablas como `memory_entities` lo exponen en el orden de
//! algunos resultados y un cambio de orden debe verse.
//!
//! El esquema se compara SIN las tablas virtuales `vec0` ni sus sombras: la migración 1 no las
//! toca ni las crea, y la migración de vectores las retira.
//!
//! Puerta pública: [`TABLAS_DE_DATOS`], [`HuellaTabla`], [`huella_tabla`], [`huellas_de_tablas`],
//! [`EntradaEsquema`], [`esquema_normalizado`], [`huella_esquema`], [`secuencias`] y
//! [`normalizar_sql`].

use super::existe_tabla;
use crate::almacen::sqlite::{Conexion, Fila, Valor};
use crate::cifra::Sha256;
use crate::error::{ErrorAlmacen, ErrorSqlite};

/// Las 18 tablas de datos (incluida la heredada `user_preferences`, que el esquema actual ya no
/// crea pero las bases viejas conservan, las cuatro tablas de la migración 3: capas, historial
/// y propuestas de preferencias y marcas de los hooks, las dos de la migración 4: estado de los
/// pendientes e histórico de cerrados, y la de la migración 5: tráfico de la Colmena). Lista fija: es lo que permite componer el
/// SQL de la huella sin aceptar nombres de nadie. Las nuevas van al final para no mover el orden
/// de las que ya se compararon con Node.
pub const TABLAS_DE_DATOS: [&str; 18] = [
    "memories",
    "memory_entities",
    "memory_edges",
    "memory_corecall",
    "memory_semantic_edges",
    "memory_sibling_edges",
    "corpus_meta",
    "experiments",
    "sessions",
    "hive_serves",
    "user_preferences",
    "capas",
    "preferencias_revisiones",
    "preferencias_propuestas",
    "marcas_de_hook",
    "pendientes_estado",
    "pendientes_cerradas",
    "colmena_trafico",
];

const ESQUEMA: &str = "SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY rowid";
const SECUENCIAS: &str = "SELECT name, seq FROM sqlite_sequence ORDER BY name";

/// Recuento y huella de una tabla de datos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HuellaTabla {
    /// Nombre de la tabla (siempre uno de [`TABLAS_DE_DATOS`]).
    pub tabla: &'static str,
    /// Número de filas.
    pub filas: u64,
    /// SHA-256 de la codificación canónica de todas las filas.
    pub huella: [u8; 32],
}

/// Una entrada de `sqlite_schema` ya normalizada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntradaEsquema {
    /// `table`, `index` o `trigger`.
    pub tipo: String,
    /// Nombre del objeto.
    pub nombre: String,
    /// Tabla a la que pertenece (`tbl_name`).
    pub tabla: String,
    /// Sentencia de creación con el espacio en blanco normalizado; `None` en los autoíndices.
    pub sql: Option<String>,
}

/// ¿Es la tabla virtual `vec0` de un espacio vectorial o una de sus sombras? Se decide por
/// `tbl_name` para que también caigan sus autoíndices (`sqlite_autoindex_memories_vec_...`).
fn es_de_vec0(tabla: &str) -> bool {
    ["memories_vec", "memories_lesson_vec"]
        .iter()
        .any(|base| tabla == *base || tabla.strip_prefix(base).is_some_and(|r| r.starts_with('_')))
}

/// Normaliza el SQL de `sqlite_schema` para compararlo entre versiones: espacio en blanco
/// colapsado a uno, y ninguno junto a `(`, `)` ni `,`. Causa raíz: SQLite guarda el texto
/// TAL CUAL se tecleó, y Node (plantillas con sangría) y Rust (constantes propias) no teclean
/// igual; el contenido sí. Mismo algoritmo, carácter a carácter, que `normalizarSql` del
/// generador.
pub fn normalizar_sql(sql: &str) -> String {
    let mut salida = String::with_capacity(sql.len());
    let mut pendiente = false;
    for c in sql.chars() {
        if c.is_whitespace() {
            pendiente = true;
            continue;
        }
        if pendiente
            && !salida.is_empty()
            && !salida.ends_with(['(', ','])
            && !matches!(c, '(' | ')' | ',')
        {
            salida.push(' ');
        }
        pendiente = false;
        salida.push(c);
    }
    salida
}

/// `sqlite_schema` normalizado y por orden de creación, sin `vec0` ni sus sombras.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura de `sqlite_schema`.
pub fn esquema_normalizado(c: &Conexion) -> Result<Vec<EntradaEsquema>, ErrorAlmacen> {
    let filas = c.preparar(ESQUEMA)?.filas(&[], |f| {
        Ok(EntradaEsquema {
            tipo: f.texto(0)?.to_owned(),
            nombre: f.texto(1)?.to_owned(),
            tabla: f.texto(2)?.to_owned(),
            sql: f.opcional(3, |f, i| f.texto(i).map(normalizar_sql))?,
        })
    })?;
    Ok(filas
        .into_iter()
        .filter(|e| !es_de_vec0(&e.tabla))
        .collect())
}

/// SHA-256 del esquema normalizado: una línea `tipo|nombre|tabla|sql` por objeto.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura del esquema.
pub fn huella_esquema(c: &Conexion) -> Result<[u8; 32], ErrorAlmacen> {
    let mut h = Sha256::new();
    for e in esquema_normalizado(c)? {
        let linea = format!(
            "{}|{}|{}|{}\n",
            e.tipo,
            e.nombre,
            e.tabla,
            e.sql.as_deref().unwrap_or("")
        );
        h.actualizar(linea.as_bytes());
    }
    Ok(h.finalizar())
}

/// Contadores de `AUTOINCREMENT` (`sqlite_sequence`) por nombre de tabla, sin los de las
/// sombras de `vec0`. Un contador distinto reutilizaría ids de memorias ya borradas.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura de `sqlite_sequence`.
pub fn secuencias(c: &Conexion) -> Result<Vec<(String, i64)>, ErrorAlmacen> {
    // `sqlite_sequence` solo existe cuando se ha creado alguna tabla con `AUTOINCREMENT`.
    if !existe_tabla(c, "sqlite_sequence")? {
        return Ok(Vec::new());
    }
    let filas = c
        .preparar(SECUENCIAS)?
        .filas(&[], |f| Ok((f.texto(0)?.to_owned(), f.entero(1)?)))?;
    Ok(filas.into_iter().filter(|(n, _)| !es_de_vec0(n)).collect())
}

/// Añade al hash la codificación canónica de la fila actual (`rowid` + columnas).
pub(crate) fn codificar_fila(f: &Fila<'_>, h: &mut Sha256) -> Result<(), ErrorSqlite> {
    h.actualizar(&f.entero(0)?.to_le_bytes());
    for i in 1..f.columnas() {
        match f.valor(i)? {
            Valor::Nulo => h.actualizar(&[0]),
            Valor::Entero(v) => {
                h.actualizar(&[1]);
                h.actualizar(&v.to_le_bytes());
            }
            Valor::Real(v) => {
                h.actualizar(&[2]);
                h.actualizar(&v.to_bits().to_le_bytes());
            }
            Valor::Texto(t) => {
                h.actualizar(&[3]);
                h.actualizar(&(t.len() as u64).to_le_bytes());
                h.actualizar(t.as_bytes());
            }
            Valor::Bytes(b) => {
                h.actualizar(&[4]);
                h.actualizar(&(b.len() as u64).to_le_bytes());
                h.actualizar(&b);
            }
        }
    }
    Ok(())
}

/// Recuento y huella de UNA tabla de datos. Solo acepta nombres de [`TABLAS_DE_DATOS`]: el
/// nombre entra en el SQL (no se puede ligar un identificador), así que la lista fija es la
/// defensa; cualquier otro es un error del programa, no un dato.
///
/// # Errors
///
/// [`ErrorAlmacen::Migracion`] si `tabla` no figura en [`TABLAS_DE_DATOS`]; [`ErrorAlmacen`] si
/// falla la lectura de la tabla.
pub fn huella_tabla(c: &Conexion, tabla: &str) -> Result<HuellaTabla, ErrorAlmacen> {
    let tabla = TABLAS_DE_DATOS
        .iter()
        .copied()
        .find(|t| *t == tabla)
        .ok_or_else(|| ErrorAlmacen::Migracion {
            paso: "huella".to_owned(),
            detalle: format!("«{tabla}» no es una tabla de datos del almacén"),
        })?;
    let sql = format!("SELECT rowid, * FROM {tabla} ORDER BY rowid");
    let mut h = Sha256::new();
    let filas = c
        .preparar_sin_cache(&sql)?
        .filas(&[], |f| codificar_fila(f, &mut h))?
        .len() as u64;
    Ok(HuellaTabla {
        tabla,
        filas,
        huella: h.finalizar(),
    })
}

/// Huella de cada tabla de datos que EXISTE en la base, en el orden de [`TABLAS_DE_DATOS`].
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura de alguna tabla.
pub fn huellas_de_tablas(c: &Conexion) -> Result<Vec<HuellaTabla>, ErrorAlmacen> {
    let mut salida = Vec::new();
    for tabla in TABLAS_DE_DATOS {
        if existe_tabla(c, tabla)? {
            salida.push(huella_tabla(c, tabla)?);
        }
    }
    Ok(salida)
}
