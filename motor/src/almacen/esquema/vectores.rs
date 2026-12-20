//! Migración 2, «vectores propios», y absorción de lo que un Engram 4.x (Node) escriba después
//! (especificación §2.4 y §2.7; decisiones 3 y 5 del dueño).
//!
//! Qué hace la migración (todo dentro de UNA transacción `IMMEDIATE`, que abre `mod.rs`):
//! 1. recuenta y huella las tablas de datos;
//! 2. compara el perfil del embebedor sellado en `corpus_meta` con el de este ejecutable;
//! 3. crea `memory_vectors_trigger` y `memory_vectors_lesson` (clave = id de la memoria, vector
//!    en un BLOB, cascada con la memoria: arregla en el propio esquema el F-1 de Node, el vector
//!    de lesson huérfano al borrar);
//! 4. por espacio, lee las sombras de `vec0` con [`super::vec0`], DESCARTA y cuenta los vectores
//!    huérfanos (memoria inexistente), de tipos no embebibles (`preference`, `handoff`) y
//!    nulos (norma cero, que daría distancia `NaN`), e inserta el resto;
//! 5. verifica por huella que lo releído de la tabla nueva es EXACTAMENTE lo decodificado, y que
//!    las demás tablas de datos no cambiaron;
//! 6. aplica los arreglos de datos ([`super::arreglos`], F-8) y retira las `vec0` y sus sombras
//!    de los espacios copiados; la de un espacio omitido se queda intacta (M4-03).
//!
//! Qué NO hace aquí (lo hace `mod.rs`, porque no caben en una transacción): la copia previa
//! (antes), la reapertura con comprobaciones y el `VACUUM` (después): ver `copia_previa`.
//!
//! Por qué es seguro cortarla en cualquier punto: no escribe nada fuera de la transacción, y un
//! corte antes del `COMMIT` deja el fichero en el esquema 1 intacto (lo garantiza el WAL); el
//! siguiente arranque repite desde el principio. Repetirla con `user_version = 2` no hace nada.
//!
//! Absorción (decisión 5 a): un Engram 4.x que abre un fichero migrado recrea sus `vec0` VACÍAS
//! y escribe en ellas sus vectores nuevos (y borra de ellas, con una cascada que SÍ llega a las
//! tablas nuevas porque Node abre con `foreign_keys = ON`). Al abrir con `user_version = 2` y
//! encontrar `vec0` declaradas, [`absorber`] copia esos vectores con `ON CONFLICT DO UPDATE`
//! (son más nuevos que los de Rust: la `vec0` nació vacía tras migrar), repite los arreglos de
//! datos (Node vuelve a dejar `type` NULL, `SparkStore.js:183-215`) y retira otra vez las de los
//! espacios copiados.
//!
//! Puerta pública: [`Espacio`], [`PerfilEmbebedor`] con [`PERFIL_POR_DEFECTO`],
//! [`InformeVectores`] e [`InformeEspacio`]; y, para `mod.rs`, [`migrar`], [`absorber`],
//! [`hay_vec0_declaradas`] y [`clasificar_vec0`].

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use super::arreglos::{self, InformeArreglos};
use super::huella::huellas_de_tablas;
use super::vec0::{self, Sombras, SOMBRAS_LESSON, SOMBRAS_TRIGGER};
use super::{en_transaccion_inmediata, existe_tabla, InformeMigracion};
use crate::almacen::meta;
use crate::almacen::modelo::{tipos_no_embebibles_sql, tipos_sin_lesson_sql};
use crate::almacen::sqlite::Conexion;
use crate::cifra::Sha256;
use crate::error::ErrorAlmacen;

/// Uno de los dos espacios vectoriales: el del trigger (`memories_vec`) y el de la lesson
/// (`memories_lesson_vec`, vector dual M4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Espacio {
    /// Vectores del trigger (`memories_vec`).
    Trigger,
    /// Vectores de la lesson (`memories_lesson_vec`).
    Lesson,
}

impl Espacio {
    /// Los dos, en el orden en que se migran.
    pub const TODOS: [Espacio; 2] = [Espacio::Trigger, Espacio::Lesson];

    /// Nombre corto para mensajes e informes.
    pub fn etiqueta(self) -> &'static str {
        match self {
            Espacio::Trigger => "trigger",
            Espacio::Lesson => "lesson",
        }
    }

    /// Tabla normal nueva del espacio.
    pub fn tabla(self) -> &'static str {
        match self {
            Espacio::Trigger => "memory_vectors_trigger",
            Espacio::Lesson => "memory_vectors_lesson",
        }
    }

    fn sombras(self) -> &'static Sombras {
        match self {
            Espacio::Trigger => &SOMBRAS_TRIGGER,
            Espacio::Lesson => &SOMBRAS_LESSON,
        }
    }

    /// Alta o cambio del vector. `ON CONFLICT DO UPDATE` y no `INSERT OR REPLACE`: este último
    /// borraría la fila y dispararía el borrado en cascada de nada útil; aquí solo se cambia el
    /// BLOB. Sirve a la migración (tablas vacías) y a la absorción (ids ya presentes).
    pub(crate) fn insertar(self) -> &'static str {
        match self {
            Espacio::Trigger => INSERTAR_TRIGGER,
            Espacio::Lesson => INSERTAR_LESSON,
        }
    }

    fn leer(self) -> &'static str {
        match self {
            Espacio::Trigger => LEER_TRIGGER,
            Espacio::Lesson => LEER_LESSON,
        }
    }

    /// Nombre de la tabla virtual `vec0` de Node para el espacio.
    pub(super) fn nombre_vec0(self) -> &'static str {
        self.sombras().vec0
    }

    fn de_vec0(nombre: &str) -> Option<Espacio> {
        Espacio::TODOS
            .into_iter()
            .find(|e| e.sombras().vec0 == nombre)
    }
}

/// Perfil del embebedor de este ejecutable, con los mismos textos que sella Node en
/// `corpus_meta` (`activeEmbedderProfile`, `db.js:163-180`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerfilEmbebedor {
    /// `embed_backend`.
    pub backend: &'static str,
    /// `embed_model` (nombre del fichero GGUF). `Cow` porque con `ENGRAM_QWEN_GGUF` es el nombre
    /// del fichero configurado, que no es `'static`.
    pub modelo: Cow<'static, str>,
    /// `embed_dtype`.
    pub dtype: &'static str,
    /// `embed_dim` (y dimensión que deben tener las `vec0` para copiarse).
    pub dimension: usize,
}

impl PerfilEmbebedor {
    /// El perfil ACTIVO según la configuración (`activeEmbedderProfile`): el de por defecto con
    /// `embed_model` igual al NOMBRE del fichero de `ENGRAM_QWEN_GGUF` si está definida y no
    /// vacía (`path.basename`). Es el que sellan y comparan los corpus; si el ejecutable usara
    /// siempre el por defecto, quien configura otro GGUF recibiría un aviso (o, con `STRICT`, un
    /// rechazo) contra un corpus sellado con ese mismo nombre. El backend es siempre `qwen-gguf`:
    /// el embebedor es uno solo (D-161, D-574).
    pub fn desde_config(config: &crate::config::Config) -> PerfilEmbebedor {
        let nombre = config
            .texto("ENGRAM_QWEN_GGUF")
            .filter(|g| !g.is_empty())
            .and_then(|g| std::path::Path::new(g).file_name())
            .map(|n| n.to_string_lossy().into_owned());
        match nombre {
            Some(n) => PerfilEmbebedor {
                modelo: Cow::Owned(n),
                ..PERFIL_POR_DEFECTO
            },
            None => PERFIL_POR_DEFECTO,
        }
    }
}

/// Qwen3-Embedding-0.6B Q8_0, el único embebedor de Engram desde el volteo a GGUF.
pub const PERFIL_POR_DEFECTO: PerfilEmbebedor = PerfilEmbebedor {
    backend: crate::recall::anclajes::BACKEND_POR_DEFECTO,
    modelo: Cow::Borrowed("Qwen3-Embedding-0.6B-Q8_0.gguf"),
    dtype: "gguf-q8",
    dimension: crate::embeddings::DIMENSION,
};

const CREAR_TABLAS: &str = "
    CREATE TABLE IF NOT EXISTS memory_vectors_trigger (
        memory_id INTEGER PRIMARY KEY REFERENCES memories(id) ON DELETE CASCADE,
        embedding BLOB NOT NULL
    );
    CREATE TABLE IF NOT EXISTS memory_vectors_lesson (
        memory_id INTEGER PRIMARY KEY REFERENCES memories(id) ON DELETE CASCADE,
        embedding BLOB NOT NULL
    );
";
const INSERTAR_TRIGGER: &str = "INSERT INTO memory_vectors_trigger(memory_id, embedding) VALUES (?1, ?2) ON CONFLICT(memory_id) DO UPDATE SET embedding = excluded.embedding";
const INSERTAR_LESSON: &str = "INSERT INTO memory_vectors_lesson(memory_id, embedding) VALUES (?1, ?2) ON CONFLICT(memory_id) DO UPDATE SET embedding = excluded.embedding";
const LEER_TRIGGER: &str =
    "SELECT memory_id, embedding FROM memory_vectors_trigger ORDER BY memory_id";
const LEER_LESSON: &str =
    "SELECT memory_id, embedding FROM memory_vectors_lesson ORDER BY memory_id";

/// Tablas virtuales `vec0` declaradas con DDL (`rootpage = 0`). El `LIKE` es la misma condición
/// que usa el borrado, para que lo que se lee sea exactamente lo que se retira.
const VEC0_DECLARADAS: &str = "SELECT name, sql FROM sqlite_schema WHERE type = 'table' AND rootpage = 0 AND name IN ('memories_vec', 'memories_lesson_vec') AND sql LIKE 'CREATE VIRTUAL TABLE%USING vec0%' ORDER BY rowid";
/// `1` si la memoria lleva vector en el espacio del trigger. `COALESCE` porque las filas previas a
/// la columna `type` guardan NULL (= `'memory'`, embebible); los tipos que no lo llevan son
/// `NON_EMBEDDED_TYPES` de Node (`embedding-helpers.js:41`): `preference` y `handoff` son carril
/// PUSH y no entran al KNN.
const EMBEBIBLES_TRIGGER: &str = concat!(
    "SELECT id, CASE WHEN COALESCE(type, 'memory') IN ",
    tipos_no_embebibles_sql!(),
    " THEN 0 ELSE 1 END FROM memories"
);
/// Lo mismo para el espacio del lesson, que además excluye las pendientes (`modelo::TIPOS_SIN_LESSON`).
const EMBEBIBLES_LESSON: &str = concat!(
    "SELECT id, CASE WHEN COALESCE(type, 'memory') IN ",
    tipos_sin_lesson_sql!(),
    " THEN 0 ELSE 1 END FROM memories"
);
/// Borra SOLO la tabla virtual de Engram de un espacio (`?1` es su nombre, de la lista fija de
/// [`Espacio`]), con condición exacta: `rootpage = 0` y un DDL de `vec0`. Es la única escritura
/// sobre `sqlite_schema` de todo el motor. Va por espacio, y no las dos de golpe, porque solo se
/// retira la de un espacio cuyos vectores se copiaron y verificaron (M4-03).
const BORRAR_VEC0: &str = "DELETE FROM sqlite_schema WHERE type = 'table' AND rootpage = 0 AND name = ?1 AND name IN ('memories_vec', 'memories_lesson_vec') AND sql LIKE 'CREATE VIRTUAL TABLE%USING vec0%'";
const LEER_VERSION_ESQUEMA: &str = "PRAGMA schema_version";

/// Qué pasó con un espacio.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InformeEspacio {
    /// El espacio.
    pub espacio: Espacio,
    /// ¿Había una `vec0` declarada?
    pub declarada: bool,
    /// Vectores válidos que había en la `vec0`.
    pub leidos: u64,
    /// Vectores escritos en la tabla nueva.
    pub copiados: u64,
    /// Descartados por ser de una memoria inexistente (en la lesson, el F-1 de Node).
    pub huerfanos: u64,
    /// Descartados por ser de un tipo no embebible.
    pub no_embebibles: u64,
    /// Descartados por tener norma cero.
    pub invalidos: u64,
    /// Por qué no se copió el espacio (forma desconocida, perfil o dimensión distintos): sus
    /// memorias quedan sin vector hasta que las rellena `engram preparar` (su reparación).
    pub omitido: Option<String>,
    /// SHA-256 de `(id i64 LE ‖ bytes del vector)` de lo copiado, en orden de id.
    pub huella: [u8; 32],
}

/// Informe de una migración de vectores o de una absorción.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InformeVectores {
    /// Un informe por espacio.
    pub espacios: Vec<InformeEspacio>,
    /// Diferencias entre el perfil sellado en el corpus y el de este ejecutable (vacío = igual).
    pub perfil_incompatible: Vec<String>,
    /// Tablas virtuales `vec0` retiradas.
    pub vec0_retiradas: u32,
    /// Tablas sombra retiradas.
    pub sombras_retiradas: u32,
    /// Arreglos de datos aplicados en el mismo acto.
    pub arreglos: InformeArreglos,
}

// Fallos forzados para las pruebas de corte (especificación §10): una prueba fija el punto donde
// la migración debe «morir» y comprueba que, al deshacerse, el fichero queda en el esquema 1
// intacto y que reabrir completa el trabajo. En producción `corte` es un `Ok` que el
// compilador elimina. Por hilo, para que las pruebas en paralelo no se pisen.
#[cfg(test)]
thread_local! {
    pub(super) static CORTE: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// Punto de corte con nombre (ver [`CORTE`]).
#[cfg(test)]
pub(super) fn corte(punto: &'static str) -> Result<(), ErrorAlmacen> {
    if CORTE.with(std::cell::Cell::get) == Some(punto) {
        return Err(ErrorAlmacen::Migracion {
            paso: "corte forzado".to_owned(),
            detalle: punto.to_owned(),
        });
    }
    Ok(())
}

/// Punto de corte con nombre: en producción no hace nada.
#[cfg(not(test))]
#[inline(always)]
pub(super) fn corte(_punto: &'static str) -> Result<(), ErrorAlmacen> {
    Ok(())
}

/// Migración 2 con el perfil por defecto (la entrada de `MIGRACIONES`).
pub(super) fn migracion_2(c: &Conexion) -> Result<InformeMigracion, ErrorAlmacen> {
    migrar(c, &PERFIL_POR_DEFECTO)
}

/// Migración de los vectores de `vec0` a las tablas nuevas, con el perfil del embebedor que se
/// va a usar (el demonio pasará el real, derivado del entorno). Debe correr dentro de una
/// transacción `IMMEDIATE`; si devuelve error, el llamador la deshace y no queda nada.
pub(super) fn migrar(
    c: &Conexion,
    perfil: &PerfilEmbebedor,
) -> Result<InformeMigracion, ErrorAlmacen> {
    let antes = huellas_de_tablas(c)?;
    c.ejecutar(CREAR_TABLAS)?;
    corte("tablas")?;
    let mut informe = InformeMigracion {
        tablas_creadas: vec!["memory_vectors_trigger", "memory_vectors_lesson"],
        ..InformeMigracion::default()
    };

    let declaradas = declaradas(c)?;
    let mut vectores = pasar_vectores(c, perfil, &declaradas)?;

    // Las tablas de datos no pueden haber cambiado hasta aquí: crear tablas y copiar vectores no
    // toca ninguna fila de ellas. Si cambiaran, el fallo es del programa y se deshace todo.
    // Va ANTES de los arreglos, que legítimamente cambian filas de `memories`.
    let despues = huellas_de_tablas(c)?;
    if antes != despues {
        return Err(ErrorAlmacen::Migracion {
            paso: "verificación".to_owned(),
            detalle: "las huellas de las tablas de datos cambiaron al copiar los vectores"
                .to_owned(),
        });
    }

    corte("verificado")?;
    vectores.arreglos = arreglos::aplicar(c)?;
    corte("arreglos")?;
    informe.filas_tocadas = vectores.arreglos.tipos_normalizados
        + vectores.arreglos.filas_de_topic
        + vectores.arreglos.riqueza_recalculada
        + vectores.arreglos.experimentos_aa;
    let (vec0, sombras) = retirar_vec0(c, &retirables(&declaradas, &vectores))?;
    corte("retirada")?;
    vectores.vec0_retiradas = vec0;
    vectores.sombras_retiradas = sombras;
    informe.vectores = Some(vectores);
    Ok(informe)
}

/// ¿Hay alguna `vec0` de Engram declarada? Lectura barata que decide si hace falta absorber.
pub(crate) fn hay_vec0_declaradas(c: &Conexion) -> Result<bool, ErrorAlmacen> {
    Ok(!declaradas(c)?.is_empty())
}

/// Qué hay en la `vec0` de un espacio, para quien solo quiere LEERLA (el índice de vectores sobre
/// un fichero de Node sin migrar, decisión 1 a del dueño).
pub(crate) enum DeVec0 {
    /// No hay `vec0` declarada para ese espacio.
    NoDeclarada,
    /// Hay una, pero con una forma que Engram no crea (otra serie, otro DDL, sombra ausente):
    /// no se lee y el motivo va al aviso. Mismo criterio que `importar` ([`ErrorVec0::es_forma_desconocida`]).
    Omitida(String),
    /// Vectores decodificados, por id, bit a bit lo que guardó sqlite-vec.
    Leida(vec0::LecturaVec0),
}

/// Lee la `vec0` de un espacio con el MISMO decodificador de la migración y la absorción (DRY),
/// sin escribir nada: sirve a una conexión de solo lectura. Una incoherencia del contenido es
/// un error (leer a medias daría vecinos de un corpus que no existe).
pub(crate) fn leer_de_vec0(c: &Conexion, espacio: Espacio) -> Result<DeVec0, ErrorAlmacen> {
    let declaradas = declaradas(c)?;
    let Some((_, ddl)) = declaradas.iter().find(|(e, _)| *e == espacio) else {
        return Ok(DeVec0::NoDeclarada);
    };
    match vec0::leer(c, espacio.sombras(), ddl) {
        Ok(l) => Ok(DeVec0::Leida(l)),
        Err(e) if e.es_forma_desconocida() => Ok(DeVec0::Omitida(e.to_string())),
        Err(causa) => Err(ErrorAlmacen::Vec0 {
            espacio: espacio.etiqueta().to_owned(),
            causa,
        }),
    }
}

/// Por qué un espacio NO se puede copiar, decidido SIN decodificar un solo vector: perfil del
/// embebedor distinto, forma de `vec0` desconocida o dimensión declarada distinta de la del perfil.
/// Único dueño de esa decisión: la migración y la absorción ([`importar`]) y la clasificación de
/// las `vec0` de cada recarga ([`clasificar_vec0`]) comparten criterio y no pueden discrepar.
///
/// Los vectores de otro espacio vectorial no son comparables con los de este embebedor: copiarlos
/// daría un recall corrupto sin aviso (6ª Mesa P0.5 de Node), así que se reembeben.
fn omision_previa(
    c: &Conexion,
    espacio: Espacio,
    ddl: &str,
    perfil: &PerfilEmbebedor,
    perfil_incompatible: &[String],
) -> Result<Option<String>, ErrorAlmacen> {
    if !perfil_incompatible.is_empty() {
        return Ok(Some(format!(
            "perfil del embebedor distinto: {}",
            perfil_incompatible.join("; ")
        )));
    }
    match vec0::validar_forma(c, espacio.sombras(), ddl) {
        Ok(dimension) if dimension != perfil.dimension => Ok(Some(format!(
            "dimensión {dimension} en la vec0 y {} en el perfil",
            perfil.dimension
        ))),
        Ok(_) => Ok(None),
        Err(e) if e.es_forma_desconocida() => Ok(Some(e.to_string())),
        Err(causa) => Err(ErrorAlmacen::Vec0 {
            espacio: espacio.etiqueta().to_owned(),
            causa,
        }),
    }
}

/// Las `vec0` declaradas de un fichero ya migrado, separadas por lo que se hará con ellas.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Vec0Declaradas {
    /// Hay al menos una que [`absorber`] puede copiar (reaparecida de verdad).
    pub copiables: bool,
    /// Las que se conservan a propósito intactas porque no se pueden copiar (espacio, motivo):
    /// absorberlas no copia ni retira nada, así que no se reintenta en cada recarga.
    pub conservadas: Vec<(Espacio, String)>,
}

/// Clasifica las `vec0` declaradas con el mismo criterio que la absorción ([`omision_previa`]) y
/// sin decodificar filas: antes cada recarga abría una transacción de absorción que, si el motivo
/// era la dimensión, decodificaba la `vec0` entera para descartar el resultado.
pub(crate) fn clasificar_vec0(
    c: &Conexion,
    perfil: &PerfilEmbebedor,
) -> Result<Vec0Declaradas, ErrorAlmacen> {
    let declaradas = declaradas(c)?;
    let mut clasificadas = Vec0Declaradas::default();
    if declaradas.is_empty() {
        return Ok(clasificadas);
    }
    let perfil_incompatible = meta::diferencias_de_perfil(c, perfil)?;
    for (espacio, ddl) in &declaradas {
        match omision_previa(c, *espacio, ddl, perfil, &perfil_incompatible)? {
            Some(motivo) => clasificadas.conservadas.push((*espacio, motivo)),
            None => clasificadas.copiables = true,
        }
    }
    Ok(clasificadas)
}

/// Absorbe en las tablas nuevas lo que un Engram 4.x dejó en sus `vec0` recreadas, repite los
/// arreglos de datos y, si `retirar`, las retira otra vez. Una transacción `IMMEDIATE` propia.
/// Devuelve `None` si ya no había nada (otro proceso se adelantó entre la lectura y el cerrojo) o
/// si TODAS las declaradas son de espacios omitidos: esas se conservan a propósito (M4-03) y
/// absorberlas no copia ni retira nada, así que no es una absorción (sin ello cada apertura
/// informaría de una y reabriría la conexión por nada).
///
/// `retirar = false` es para el caso (no soportado) de dos instalaciones vivas sobre el mismo
/// fichero: se absorbe sin retirar, para no dejar sin tablas al Node que sigue escribiendo, y el
/// aviso lo da el informe.
pub(crate) fn absorber(
    c: &Conexion,
    perfil: &PerfilEmbebedor,
    retirar: bool,
) -> Result<Option<InformeVectores>, ErrorAlmacen> {
    en_transaccion_inmediata(c, |c| {
        let declaradas = declaradas(c)?;
        if declaradas.is_empty() {
            return Ok(None);
        }
        let mut informe = pasar_vectores(c, perfil, &declaradas)?;
        let copiables = retirables(&declaradas, &informe);
        if copiables.is_empty() {
            // Nada se escribió (un espacio omitido no inserta) y la transacción se confirma vacía.
            return Ok(None);
        }
        informe.arreglos = arreglos::aplicar(c)?;
        corte("arreglos")?;
        if retirar {
            let (vec0, sombras) = retirar_vec0(c, &copiables)?;
            corte("retirada")?;
            informe.vec0_retiradas = vec0;
            informe.sombras_retiradas = sombras;
        }
        corte("antes-del-commit")?;
        Ok(Some(informe))
    })
}

/// Copia, filtra y verifica los vectores de las `vec0` declaradas (los dos espacios).
fn pasar_vectores(
    c: &Conexion,
    perfil: &PerfilEmbebedor,
    declaradas: &[(Espacio, String)],
) -> Result<InformeVectores, ErrorAlmacen> {
    let perfil_incompatible = meta::diferencias_de_perfil(c, perfil)?;
    // DA-14: la migración copia lo que trae `vec0` de Node con la regla del trigger en los dos espacios:
    // es el oráculo contra `sqlite-vec` y no se toca. El vector de lesson de una pendiente que
    // venga de Node queda en la tabla, el índice lo deja fuera al cargar (`CARGAR_LESSON`) y
    // `reparar` lo retira, que es el mismo camino que cualquier otro vector ajeno.
    let memorias = memorias_embebibles(c, Espacio::Trigger)?;
    let mut espacios = Vec::new();
    for espacio in Espacio::TODOS {
        let ddl = declaradas
            .iter()
            .find(|(e, _)| *e == espacio)
            .map(|(_, ddl)| ddl.as_str());
        espacios.push(importar(
            c,
            espacio,
            ddl,
            perfil,
            &perfil_incompatible,
            &memorias,
        )?);
    }
    Ok(InformeVectores {
        espacios,
        perfil_incompatible,
        vec0_retiradas: 0,
        sombras_retiradas: 0,
        arreglos: InformeArreglos::default(),
    })
}

/// `vec0` de Engram declaradas, con su DDL.
fn declaradas(c: &Conexion) -> Result<Vec<(Espacio, String)>, ErrorAlmacen> {
    let filas = c.preparar(VEC0_DECLARADAS)?.filas(&[], |f| {
        Ok((f.texto(0)?.to_owned(), f.texto(1)?.to_owned()))
    })?;
    Ok(filas
        .into_iter()
        .filter_map(|(nombre, ddl)| Espacio::de_vec0(&nombre).map(|e| (e, ddl)))
        .collect())
}

/// Id de cada memoria y si lleva vector en ese espacio (la regla es de `modelo::lleva_vector`; el
/// SQL, derivado de ella).
pub(crate) fn memorias_embebibles(
    c: &Conexion,
    espacio: Espacio,
) -> Result<HashMap<i64, bool>, ErrorAlmacen> {
    let sql = match espacio {
        Espacio::Trigger => EMBEBIBLES_TRIGGER,
        Espacio::Lesson => EMBEBIBLES_LESSON,
    };
    let filas = c
        .preparar(sql)?
        .filas(&[], |f| Ok((f.entero(0)?, f.entero(1)? == 1)))?;
    Ok(filas.into_iter().collect())
}

/// Bytes `f32` little-endian de un vector: los mismos que recibía `vec0` desde
/// `embeddingToBuffer` (`embedding-helpers.js:162`).
fn a_bytes(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// Suma del cuadrado de los componentes; cero = vector nulo.
fn norma_cuadrada(v: &[f32]) -> f64 {
    v.iter().map(|x| f64::from(*x) * f64::from(*x)).sum()
}

/// Importa UN espacio: lee su `vec0` (si la hay y es legible), filtra, inserta y verifica.
fn importar(
    c: &Conexion,
    espacio: Espacio,
    ddl: Option<&str>,
    perfil: &PerfilEmbebedor,
    perfil_incompatible: &[String],
    memorias: &HashMap<i64, bool>,
) -> Result<InformeEspacio, ErrorAlmacen> {
    let mut informe = InformeEspacio {
        espacio,
        declarada: ddl.is_some(),
        leidos: 0,
        copiados: 0,
        huerfanos: 0,
        no_embebibles: 0,
        invalidos: 0,
        omitido: None,
        huella: Sha256::new().finalizar(),
    };
    let Some(ddl) = ddl else {
        return Ok(informe);
    };
    if let Some(motivo) = omision_previa(c, espacio, ddl, perfil, perfil_incompatible)? {
        informe.omitido = Some(motivo);
        return Ok(informe);
    }
    let lectura = match vec0::leer(c, espacio.sombras(), ddl) {
        Ok(l) => l,
        // Lo que `omision_previa` no ve sin leer filas (p. ej. `_rowids` con claves de texto).
        Err(e) if e.es_forma_desconocida() => {
            informe.omitido = Some(e.to_string());
            return Ok(informe);
        }
        Err(causa) => {
            return Err(ErrorAlmacen::Vec0 {
                espacio: espacio.etiqueta().to_owned(),
                causa,
            })
        }
    };

    informe.leidos = lectura.vectores.len() as u64;
    let mut conservados: Vec<(i64, Vec<u8>)> = Vec::with_capacity(lectura.vectores.len());
    for (id, vector) in lectura.vectores {
        match memorias.get(&id) {
            None => informe.huerfanos += 1,
            Some(false) => informe.no_embebibles += 1,
            Some(true) if norma_cuadrada(&vector) == 0.0 => informe.invalidos += 1,
            Some(true) => conservados.push((id, a_bytes(&vector))),
        }
    }
    let mut esperada = Sha256::new();
    let mut insertar = c.preparar(espacio.insertar())?;
    for (id, bytes) in &conservados {
        esperada.actualizar(&id.to_le_bytes());
        esperada.actualizar(bytes);
        insertar.ejecutar(&[id, bytes])?;
    }
    drop(insertar);
    informe.copiados = conservados.len() as u64;
    informe.huella = esperada.finalizar();
    corte(match espacio {
        Espacio::Trigger => "copiado-trigger",
        Espacio::Lesson => "copiado-lesson",
    })?;

    // Verificación: lo releído de la tabla nueva (solo los ids copiados: en una absorción la
    // tabla trae además los vectores que Rust ya tenía) es bit a bit lo decodificado.
    let ids: HashSet<i64> = conservados.iter().map(|(id, _)| *id).collect();
    let (huella, filas) = huella_releida(c, espacio, &ids)?;
    if filas != informe.copiados || huella != informe.huella {
        return Err(ErrorAlmacen::Migracion {
            paso: format!("verificación de {}", espacio.etiqueta()),
            detalle: format!(
                "lo releído de {} no coincide con lo decodificado ({filas} filas frente a {})",
                espacio.tabla(),
                informe.copiados
            ),
        });
    }
    Ok(informe)
}

/// Huella y número de filas de las filas de la tabla nueva cuyo id está en `ids`, por id.
fn huella_releida(
    c: &Conexion,
    espacio: Espacio,
    ids: &HashSet<i64>,
) -> Result<([u8; 32], u64), ErrorAlmacen> {
    let mut h = Sha256::new();
    let mut filas = 0u64;
    c.preparar(espacio.leer())?.filas(&[], |f| {
        let id = f.entero(0)?;
        if ids.contains(&id) {
            h.actualizar(&id.to_le_bytes());
            h.actualizar(f.bytes(1)?);
            filas += 1;
        }
        Ok(())
    })?;
    Ok((h.finalizar(), filas))
}

/// Las `vec0` declaradas que se pueden retirar: SOLO las de los espacios cuyos vectores se
/// copiaron y verificaron (`omitido` vacío).
///
/// CAUSA RAÍZ (auditoría 09/12, M4-03): se retiraban todas las declaradas, también las de un
/// espacio `omitido` (forma desconocida, otra dimensión, otro perfil del embebedor), y sus vectores
/// desaparecían del fichero sin haberse copiado a ninguna parte (en la absorción ni siquiera hay
/// copia previa). Un espacio que no se pudo copiar se queda intacto en la base del usuario; sus
/// memorias se reembeben igual, porque no tienen vector en las tablas nuevas.
fn retirables(
    declaradas: &[(Espacio, String)],
    informe: &InformeVectores,
) -> Vec<(Espacio, String)> {
    declaradas
        .iter()
        .filter(|(espacio, _)| {
            informe
                .espacios
                .iter()
                .any(|e| e.espacio == *espacio && e.omitido.is_none())
        })
        .cloned()
        .collect()
}

/// Retira TODAS las `vec0` de Engram que sigan declaradas, con sus sombras: su contenido queda
/// sustituido. Lo pide quien vuelve a sellar el perfil del embebedor tras reembeber el corpus
/// ([`crate::almacen::meta::sellar_perfil`]), en la MISMA transacción del sello.
///
/// CAUSA RAÍZ (D-734): la migración conserva intactas las `vec0` que no puede copiar (M4-03), entre
/// ellas las de otro embebedor, y decide si son copiables comparando el perfil SELLADO en la base
/// con el activo. Al reindexar, el sello pasa a ser el activo y la siguiente apertura en escritura
/// las veía compatibles y las ABSORBÍA, pisando los vectores recién reembebidos con los del
/// embebedor viejo (pasó con el banco de `evaluar`: similitudes de 0,03). Retirarlas al sellar es
/// correcto porque, con todo el corpus reembebido, ya no guardan nada que no esté en las tablas
/// nuevas; y hacerlo en el mismo acto impide que un sello sin retirada quede a la vista de otro
/// proceso.
///
/// # Errors
///
/// Los de [`retirar_vec0`].
pub(crate) fn retirar_vec0_sustituidas(c: &Conexion) -> Result<(u32, u32), ErrorAlmacen> {
    retirar_vec0(c, &declaradas(c)?)
}

/// Retira las `vec0` dadas (las [`retirables`]) y sus sombras (decisión 3 a, §2.3). Devuelve
/// cuántas tablas virtuales y cuántas sombras quitó.
///
/// Por qué por `writable_schema` y no con `DROP TABLE`: sin el módulo `vec0` cargado SQLite
/// responde `no such module: vec0` al `DROP` de la virtual. Se quitan sus filas de
/// `sqlite_schema` (tienen `rootpage = 0`: no dejan páginas huérfanas) con el modo defensivo
/// apagado SOLO en esta conexión y SOLO durante la sentencia, y luego las sombras con `DROP`
/// normal (que además limpia sus filas de `sqlite_sequence`). Todo va junto: borrar solo las
/// sombras dejaría una `vec0` inservible para un Node 4.x.
///
/// Salvaguardas: condición exacta del `DELETE` y exigir que borre justo tantas filas como
/// tablas declaradas; las banderas se restauran pase lo que pase; y se sube `schema_version`
/// a mano porque, si faltara alguna sombra, ningún `DROP` lo haría y las otras conexiones
/// seguirían con la definición vieja en caché.
fn retirar_vec0(
    c: &Conexion,
    declaradas: &[(Espacio, String)],
) -> Result<(u32, u32), ErrorAlmacen> {
    if declaradas.is_empty() {
        return Ok((0, 0));
    }
    c.modo_defensivo(false)?;
    c.esquema_escribible(true)?;
    let borradas = borrar_filas_de_esquema(c, declaradas);
    // Restaurar ANTES de mirar el resultado: una conexión que se queda con el modo defensivo
    // apagado sería un agujero para el resto de su vida.
    let restaurado = c.esquema_escribible(false).and(c.modo_defensivo(true));
    let borradas = borradas?;
    restaurado?;
    if borradas != declaradas.len() as u64 {
        return Err(ErrorAlmacen::Migracion {
            paso: "retirar vec0".to_owned(),
            detalle: format!(
                "el DELETE de sqlite_schema borró {borradas} filas y se esperaban {}",
                declaradas.len()
            ),
        });
    }
    corte("retirada-parcial")?;
    let mut sombras = 0u32;
    for (espacio, _) in declaradas {
        for nombre in espacio.sombras().nombres {
            if existe_tabla(c, nombre)? {
                // Nombre de una lista fija del programa (solo letras y `_`), nunca de un dato.
                c.preparar_sin_cache(&format!("DROP TABLE \"{nombre}\""))?
                    .ejecutar(&[])?;
                sombras += 1;
            }
        }
    }
    Ok((declaradas.len() as u32, sombras))
}

/// El `DELETE` de `sqlite_schema` de cada `vec0` dada y la subida de `schema_version`, con el
/// esquema escribible.
fn borrar_filas_de_esquema(
    c: &Conexion,
    declaradas: &[(Espacio, String)],
) -> Result<u64, ErrorAlmacen> {
    let mut borradas = 0;
    for (espacio, _) in declaradas {
        borradas += c
            .preparar(BORRAR_VEC0)?
            .ejecutar(&[&espacio.nombre_vec0()])?;
    }
    corte("ventana")?;
    let version = c
        .preparar(LEER_VERSION_ESQUEMA)?
        .una(&[], |f| f.entero(0))?
        .unwrap_or(0);
    // Mismo caso que `fijar_version`: el número no admite parámetro y es un entero del programa.
    c.preparar_sin_cache(&format!("PRAGMA schema_version = {}", version + 1))?
        .ejecutar(&[])?;
    Ok(borradas)
}
