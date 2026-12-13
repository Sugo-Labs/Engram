//! Arreglos de DATOS idempotentes que Node repetía en cada `openDatabase` de cada proceso
//! (F-8, DA-9 de la especificación) y que aquí se ejecutan UNA vez por transición de esquema:
//! la migración de vectores del paso 4 y la absorción de un fichero tocado por Node los llamarán
//! dentro de su transacción.
//!
//! Causa raíz del cambio (F-8): en Node corrían también desde guiones y ventanas a la vez, cada
//! una pagando un escaneo de `memories` y compitiendo por el cerrojo de escritura solo para no
//! cambiar nada. Siguen siendo idempotentes (dos pasadas = una), de modo que repetirlos tras una
//! absorción, o por un Node 4.x que vuelva a dejar `type` NULL en sus altas
//! (`SparkStore.js:183-215`), es seguro.
//!
//! Qué incluye (orden de Node irrelevante: ningún arreglo lee lo que escribe otro):
//! - `type` NULL a `'memory'` (`db.js:538`);
//! - `kind` de experimentos `aa-*` (`db.js:876`);
//! - canonicalización de FORMATO de los topics (`db.js:950`, `topics.js:normalizeTopicsInPlace`);
//! - recálculo de `interaction_richness` con la fórmula vigente, sellado en
//!   `corpus_meta.richness_formula` (`db.js:955`, `backfillInteractionRichness`).
//!
//! Qué NO incluye: la purga de vectores de tipos no embebibles (`db.js:556-557`), que opera sobre
//! tablas de vectores y es de la migración de vectores (paso 4).
//!
//! Puerta pública: [`aplicar`] e [`InformeArreglos`]. El llamador abre la transacción
//! (`IMMEDIATE`): el sello de la riqueza se comprueba dentro de ella, que es lo que en Node hacía
//! la «doble comprobación» tras tomar el cerrojo.

use crate::almacen::fusion_topics::reasignar_topic;
use crate::almacen::meta;
use crate::almacen::sqlite::{Conexion, Valor};
use crate::error::ErrorAlmacen;
use crate::vocabulario::normalizar_topic;

/// Id de la fórmula vigente de `interaction_richness`: vive junto a la fórmula (`uso.rs`), para
/// que quien la cambie suba el id en el mismo acto y todas las bases se recalculen solas.
use crate::almacen::uso::FORMULA_ID as RICHNESS_FORMULA_ID;

/// Clave de `corpus_meta` donde se sella la fórmula con la que se recalculó la columna.
const CLAVE_SELLO_RIQUEZA: &str = "richness_formula";

const TIPOS_NULOS: &str = "UPDATE memories SET type = 'memory' WHERE type IS NULL";
/// Los A/A del motor se llaman `aa-*` (así los crea `pulse --create-aa`); los antiguos nacieron
/// `'ab'` porque la API no recibía el tipo. Nunca degrada a `'ab'` un `'aa'` marcado a mano.
const EXPERIMENTOS_AA: &str =
    "UPDATE experiments SET kind = 'aa' WHERE kind <> 'aa' AND name LIKE 'aa-%'";
const TOPICS_DISTINTOS: &str =
    "SELECT DISTINCT topic FROM memories WHERE topic IS NOT NULL AND topic != ''";
/// Solo reescribe las filas cuyo valor difiere: cada `UPDATE` dispara el disparador de FTS y
/// reescribir filas ya correctas sería reindexado inútil. No toca `updated_at` (no es una
/// edición de contenido).
///
/// La fórmula es la función SQL `engram_riqueza` (`uso.rs`), registrada en toda conexión: la
/// misma que usan `mark_useful` y el refresco por exposición, sin segunda copia en una cadena SQL.
const RECALCULAR_RIQUEZA: &str = "UPDATE memories SET interaction_richness = engram_riqueza(useful_sum, recall_count) WHERE interaction_richness IS NOT engram_riqueza(useful_sum, recall_count)";

/// Cuántas filas tocó cada arreglo (todo ceros = la base ya estaba en condiciones).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InformeArreglos {
    /// Filas con `type` NULL pasadas a `'memory'`.
    pub tipos_normalizados: u64,
    /// Experimentos `aa-*` corregidos a `kind = 'aa'`.
    pub experimentos_aa: u64,
    /// Topics distintos que cambiaron de forma.
    pub topics_cambiados: usize,
    /// Filas de `memories` cuyo topic se reescribió.
    pub filas_de_topic: u64,
    /// Filas cuya riqueza se recalculó (0 si el sello ya era el vigente y no se hizo nada).
    pub riqueza_recalculada: u64,
}

/// Aplica los cuatro arreglos. Requiere el esquema de la migración 1 (tablas `memories`,
/// `experiments` y `corpus_meta`, con `kind`, `type` y las columnas de riqueza) y que el llamador
/// tenga abierta una transacción.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falta alguna tabla o columna del esquema de la migración 1 o falla alguna
/// sentencia de SQLite.
pub fn aplicar(c: &Conexion) -> Result<InformeArreglos, ErrorAlmacen> {
    // Antes de ESTE arreglo toda la corrección dependía de que cada consulta recordase escribir
    // `COALESCE(type,'memory')`; dejar NULL y 'memory' como dos formas del mismo valor ya costó
    // candidatos ciegos en la cosecha (fix 3.25.0 de Node). Se conservan los COALESCE como defensa
    // en profundidad. NUNCA pisa 'preference'/'prospective'/'handoff' (nacieron con tipo explícito).
    let mut informe = InformeArreglos {
        tipos_normalizados: c.preparar(TIPOS_NULOS)?.ejecutar(&[])?,
        experimentos_aa: c.preparar(EXPERIMENTOS_AA)?.ejecutar(&[])?,
        ..InformeArreglos::default()
    };
    normalizar_topics(c, &mut informe)?;
    informe.riqueza_recalculada = recalcular_riqueza(c)?;
    Ok(informe)
}

/// Canonicaliza el FORMATO de los topics y colapsa los que quedan idénticos («Arquitectura» y
/// «arquitectura» pasan a «arquitectura»). NO es fusión semántica: eso lo firma el dueño a mano.
/// No toca `updated_at` (canonicalización, no edición) ni vectores (el topic no se vectoriza).
/// La función de formato es la de `vocabulario` (la misma que usa la captura), no una copia.
fn normalizar_topics(c: &Conexion, informe: &mut InformeArreglos) -> Result<(), ErrorAlmacen> {
    // Un topic que no sea texto (columna con afinidad TEXT: solo un BLOB colado a mano) no tiene
    // forma canónica que calcular; se deja como está en vez de bloquear la apertura por él.
    let distintos = c.preparar(TOPICS_DISTINTOS)?.filas(&[], |f| f.valor(0))?;
    for valor in distintos {
        let Valor::Texto(viejo) = valor else { continue };
        let Some(nuevo) = normalizar_topic(Some(&viejo)) else {
            continue;
        };
        if nuevo == viejo {
            continue;
        }
        informe.topics_cambiados += 1;
        // El `UPDATE` es el de la fusión de topics, su único dueño (M4-15 a).
        informe.filas_de_topic += reasignar_topic(c, &viejo, &nuevo)?;
    }
    Ok(())
}

/// Recalcula `interaction_richness` de toda la tabla con la fórmula vigente y la sella. Barato en
/// régimen: con el sello vigente solo cuesta una lectura de `corpus_meta`.
///
/// Por qué existe (4.20.0 de Node): hasta 4.18.x la columna guardaba `log(1+palabras)/10` y
/// estaba sucia (filas previas a la columna en el 0,5 de la migración que `correct` y `supersede`
/// nunca recalculaban). Alinear el histórico UNA vez por base hace que toda instalación, limpia o
/// actualizada, herede el arreglo sin parches locales.
fn recalcular_riqueza(c: &Conexion) -> Result<u64, ErrorAlmacen> {
    // `value` puede ser NULL (la columna lo admite): equivale a «sin sello», como `getMeta` de Node.
    let sello = meta::leer_en(c, CLAVE_SELLO_RIQUEZA)?;
    if sello.as_deref() == Some(RICHNESS_FORMULA_ID) {
        return Ok(0);
    }
    let filas = c.preparar(RECALCULAR_RIQUEZA)?.ejecutar(&[])?;
    meta::fijar_en(c, CLAVE_SELLO_RIQUEZA, RICHNESS_FORMULA_ID)?;
    Ok(filas)
}
