//! Entidades del grafo-lite: asociarlas a una memoria (`Graph.setMemoryEntities`, `Graph.js:88`)
//! y consultar los vecinos por entidad compartida (`Graph.getEntityNeighbors`, `Graph.js:149`).
//!
//! Los vecinos tienen dos ramas, como en Node: con aristas PMI refrescadas se leen de
//! `memory_edges`; sin ellas, se ponderan por IDF de la entidad-puente. El IDF usa un logaritmo
//! que Node calcula en JavaScript (`Math.log`, `Graph.js:232`) y aquí sale de `ln_como_js`, el
//! logaritmo de fdlibm adoptado (mismos bits que `Math.log` de V8 en cualquier sistema).
//!
//! Puerta pública: [`poner_entidades`], [`ResultadoEntidades`], [`vecinos_por_entidad`],
//! [`VecinoEntidad`] y [`PuntuacionVecino`].

use std::collections::{HashMap, HashSet};

use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::{ids_json, CampoFila};
use crate::almacen::sqlite::{Conexion, NumeroJs};
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::compat_js::{recortar_js, redondear_js};
use crate::error::ErrorAlmacen;
use crate::inferencia::matematicas::ln_como_js;
use crate::json::{objeto, Valor as Json};
use crate::vocabulario::clave_de_casado;

/// `Graph.setMemoryEntities`, reemplazo previo (`Graph.js:104`).
const BORRAR_ENTIDADES: &str = "DELETE FROM memory_entities WHERE memory_id = ?1";
/// `Graph.setMemoryEntities`, alta idempotente por la PK `(memory_id, entity)` (`Graph.js:106`).
const INSERTAR_ENTIDAD: &str =
    "INSERT OR IGNORE INTO memory_entities(memory_id, entity, entity_display) VALUES (?1, ?2, ?3)";

/// `Graph.getEntityNeighbors`, ¿hay aristas PMI? (`Graph.js:162`).
const HAY_ARISTAS_PMI: &str = "SELECT 1 FROM memory_edges WHERE pmi_score IS NOT NULL LIMIT 1";
/// `Graph.getEntityNeighbors`, rama PMI (`Graph.js:187-201`). `?1` son las semillas, `?2` las
/// excluidas y `?3` el tope. Node escribe las listas como `IN (?, ?...)` con los binds en orden de
/// aparición; aquí cada lista es un parámetro (`json_each`), así que el orden de los binds deja de
/// importar. El filtro de activas cae sobre la vecina candidata, no sobre la semilla (comentario
/// de `Graph.js:169-186`).
const VECINOS_PMI: &str = "SELECT DISTINCT CASE WHEN memory_id_a IN (SELECT value FROM json_each(?1)) THEN memory_id_b ELSE memory_id_a END AS id, entity, pmi_score, MAX(cooccurrence_count) AS cooccur FROM memory_edges WHERE (memory_id_a IN (SELECT value FROM json_each(?1)) OR memory_id_b IN (SELECT value FROM json_each(?1))) AND CASE WHEN memory_id_a IN (SELECT value FROM json_each(?1)) THEN memory_id_b ELSE memory_id_a END NOT IN (SELECT value FROM json_each(?2)) AND CASE WHEN memory_id_a IN (SELECT value FROM json_each(?1)) THEN memory_id_b ELSE memory_id_a END IN (SELECT id FROM memories WHERE superseded_by IS NULL) GROUP BY id, entity ORDER BY pmi_score DESC NULLS LAST, cooccur DESC LIMIT ?3";
/// Forma de display de una entidad (`Graph.js:204` y `:260`). Sin `ORDER BY`, como en Node.
const DISPLAY_DE_ENTIDAD: &str =
    "SELECT COALESCE(entity_display, entity) AS e FROM memory_entities WHERE entity = ?1 LIMIT 1";
/// `Graph.getEntityNeighbors`, corpus activo para el IDF (`Graph.js:220`).
const TOTAL_ACTIVAS: &str = "SELECT COUNT(*) AS n FROM memories WHERE superseded_by IS NULL";
/// `Graph.getEntityNeighbors`, frecuencia de documento de las entidades de las semillas
/// (`Graph.js:221-228`).
const FRECUENCIA_DE_ENTIDADES: &str = "SELECT e.entity AS entity, COUNT(DISTINCT e.memory_id) AS df FROM memory_entities e JOIN memories m ON m.id = e.memory_id WHERE m.superseded_by IS NULL AND e.entity IN (SELECT entity FROM memory_entities WHERE memory_id IN (SELECT value FROM json_each(?1))) GROUP BY e.entity";
/// `Graph.getEntityNeighbors`, pares (vecina, entidad-puente) activos no excluidos
/// (`Graph.js:235-242`). Sin `ORDER BY`: el orden de las filas decide qué entidad-puente gana un
/// empate de IDF, como en Node.
const PARES_VECINA_ENTIDAD: &str = "SELECT ne.memory_id AS id, ne.entity AS entity FROM memory_entities ne JOIN memories m ON m.id = ne.memory_id WHERE m.superseded_by IS NULL AND ne.memory_id NOT IN (SELECT value FROM json_each(?2)) AND ne.entity IN (SELECT entity FROM memory_entities WHERE memory_id IN (SELECT value FROM json_each(?1)))";

/// Tope por defecto de vecinos (`Graph.js:151`).
const LIMITE_POR_DEFECTO: i64 = 3;

/// Lo que devolvía `setMemoryEntities`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResultadoEntidades {
    /// Filas realmente insertadas (`changes` de cada `INSERT OR IGNORE`).
    pub anadidas: u64,
    /// Entidades únicas válidas de la entrada.
    pub distintas: usize,
}

/// Asocia entidades a una memoria. Idempotente (`INSERT OR IGNORE`), deduplica por clave de casado
/// dentro de la propia entrada conservando la primera forma de display, e ignora las vacías.
/// Con `reemplazar` borra antes las que tuviera (re-etiquetado).
///
/// Atómica con un punto de guardado, como la sub-transacción de better-sqlite3: el reemplazo y las
/// altas se hacen juntos o no se hace nada.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla el borrado o el alta en SQLite; el punto de guardado revierte ambos.
pub fn poner_entidades(
    t: &mut Transaccion<'_>,
    id: IdMemoria,
    entidades: &[String],
    reemplazar: bool,
) -> Result<ResultadoEntidades, ErrorAlmacen> {
    let mut vistas = HashSet::new();
    let mut filas: Vec<(String, &str)> = Vec::new();
    for crudo in entidades {
        // `String(raw).trim()` y clave de casado: la misma que el resto del motor.
        let display = recortar_js(crudo);
        if display.is_empty() {
            continue;
        }
        let norma = clave_de_casado(display);
        if norma.is_empty() || !vistas.insert(norma.clone()) {
            continue;
        }
        filas.push((norma, display));
    }
    t.anidada(|t| {
        let c = t.conexion();
        if reemplazar {
            c.preparar(BORRAR_ENTIDADES)?
                .ejecutar(&[&NumeroJs::from(id)])?;
        }
        let mut anadidas = 0;
        for (norma, display) in &filas {
            anadidas +=
                c.preparar(INSERTAR_ENTIDAD)?
                    .ejecutar(&[&NumeroJs::from(id), norma, display])?;
        }
        Ok(ResultadoEntidades {
            anadidas,
            distintas: filas.len(),
        })
    })
}

/// De dónde sale la puntuación de un vecino por entidad.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PuntuacionVecino {
    /// Rama PMI: el `pmi_score` de la arista (`NULL` si no hubo co-recall).
    Pmi(Option<f64>),
    /// Rama IDF: peso acumulado de las entidades compartidas, redondeado a 3 decimales.
    Idf(f64),
}

/// Un vecino por entidad compartida (`getEntityNeighbors`).
#[derive(Debug, Clone, PartialEq)]
pub struct VecinoEntidad {
    /// La memoria vecina (activa).
    pub id: IdMemoria,
    /// Forma de display de la entidad-puente.
    pub entidad_puente: String,
    /// Entidades que comparte (siempre 1 en la rama PMI, que mira una arista por entidad).
    pub compartidas: i64,
    /// Puntuación de la rama que lo produjo.
    pub puntuacion: PuntuacionVecino,
}

impl VecinoEntidad {
    /// La forma JSON de Node: `pmi_score` en la rama PMI e `idf_score` en la rama IDF.
    pub fn a_json(&self) -> Json {
        let (clave, valor) = match self.puntuacion {
            PuntuacionVecino::Pmi(p) => ("pmi_score", p.map_or(Json::Nulo, Json::Numero)),
            PuntuacionVecino::Idf(v) => ("idf_score", Json::Numero(v)),
        };
        objeto([
            ("id", self.id.a_json()),
            ("bridge_entity", Json::Texto(self.entidad_puente.clone())),
            ("shared", Json::Numero(self.compartidas as f64)),
            (clave, valor),
        ])
    }
}

/// Vecinos por entidad compartida: memorias ACTIVAS distintas de las semillas que comparten al
/// menos una entidad con alguna (`Graph.getEntityNeighbors`). `semillas` y `excluir` son ids ya
/// enteros (Node filtra con `Number.isInteger`; el llamador lo hace al convertir). `limite`
/// ausente, cero o negativo vale 3, como en Node.
///
/// Con alguna arista PMI calculada manda el PMI; sin ninguna, el IDF. Un vecino supersedido no sale
/// nunca por ninguna de las dos ramas (asimetría corregida en Node el 2026-07-28).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla alguna lectura en SQLite.
pub fn vecinos_por_entidad(
    l: &Lectura<'_>,
    semillas: &[IdMemoria],
    limite: Option<i64>,
    excluir: &[IdMemoria],
) -> Result<Vec<VecinoEntidad>, ErrorAlmacen> {
    let limite = limite.filter(|n| *n > 0).unwrap_or(LIMITE_POR_DEFECTO);
    let mut vistas = HashSet::new();
    let semillas: Vec<IdMemoria> = semillas
        .iter()
        .copied()
        .filter(|s| vistas.insert(*s))
        .collect();
    if semillas.is_empty() {
        return Ok(Vec::new());
    }
    let mut excluidas = semillas.clone();
    excluidas.extend_from_slice(excluir);
    let (json_semillas, json_excluidas) = (ids_json(&semillas)?, ids_json(&excluidas)?);
    let c = l.conexion();

    let hay_grafo = c.preparar(HAY_ARISTAS_PMI)?.una(&[], |_| Ok(()))?.is_some();
    if hay_grafo {
        let filas = c.preparar(VECINOS_PMI)?.filas(
            &[&json_semillas, &json_excluidas, &NumeroJs::from(limite)],
            |f| {
                Ok((
                    IdMemoria::leer(f, 0)?,
                    f.texto(1)?.to_owned(),
                    f.opcional(2, |f, i| f.numero(i))?,
                ))
            },
        )?;
        let mut vecinos = Vec::with_capacity(filas.len());
        for (id, entidad, pmi) in filas {
            vecinos.push(VecinoEntidad {
                id,
                entidad_puente: display_de(l, &entidad)?,
                compartidas: 1,
                puntuacion: PuntuacionVecino::Pmi(pmi),
            });
        }
        return Ok(vecinos);
    }

    // Fallback IDF (`Graph.js:216-269`).
    let total = total_de_activas(l)?;
    let df: HashMap<String, i64> = c
        .preparar(FRECUENCIA_DE_ENTIDADES)?
        .filas(&[&json_semillas], |f| {
            Ok((f.texto(0)?.to_owned(), f.entero(1)?))
        })?
        .into_iter()
        .collect();
    let idf = |entidad: &str| idf_por_frecuencia(total, df.get(entidad).copied());
    let pares = c
        .preparar(PARES_VECINA_ENTIDAD)?
        .filas(&[&json_semillas, &json_excluidas], |f| {
            Ok((IdMemoria::leer(f, 0)?, f.texto(1)?.to_owned()))
        })?;

    // Agregación en el ORDEN de las filas: la suma de f64 y el empate de IDF dependen de él.
    struct Acumulado {
        id: IdMemoria,
        compartidas: i64,
        puntuacion: f64,
        mejor_entidad: String,
        mejor_idf: f64,
    }
    let mut posicion: HashMap<IdMemoria, usize> = HashMap::new();
    let mut acumulados: Vec<Acumulado> = Vec::new();
    for (id, entidad) in pares {
        let peso = idf(&entidad);
        let i = *posicion.entry(id).or_insert_with(|| {
            acumulados.push(Acumulado {
                id,
                compartidas: 0,
                puntuacion: 0.0,
                mejor_entidad: String::new(),
                mejor_idf: f64::NEG_INFINITY,
            });
            acumulados.len() - 1
        });
        let a = &mut acumulados[i];
        a.compartidas += 1;
        a.puntuacion += peso;
        // `w > rec.bestIdf` estricto: en un empate gana la primera entidad vista.
        if peso > a.mejor_idf {
            a.mejor_idf = peso;
            a.mejor_entidad = entidad;
        }
    }
    // `(b.score - a.score) || (b.shared - a.shared) || (a.id - b.id)`: orden total.
    acumulados.sort_by(|a, b| {
        b.puntuacion
            .partial_cmp(&a.puntuacion)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.compartidas.cmp(&a.compartidas))
            .then(a.id.cmp(&b.id))
    });
    acumulados.truncate(usize::try_from(limite).unwrap_or(usize::MAX));
    let mut vecinos = Vec::with_capacity(acumulados.len());
    for a in acumulados {
        vecinos.push(VecinoEntidad {
            id: a.id,
            entidad_puente: display_de(l, &a.mejor_entidad)?,
            compartidas: a.compartidas,
            puntuacion: PuntuacionVecino::Idf(redondear_js(a.puntuacion * 1000.0) / 1000.0),
        });
    }
    Ok(vecinos)
}

/// Memorias activas (no supersedidas), tal cual. Único dueño de este recuento en el grafo
/// (auditoría 09/12, M4-15 c): lo piden el IDF de aquí y el corte de corpus vacío del PMI
/// (`pmi.rs`), que antes repetía la sentencia.
///
/// # Errors
/// El de SQLite al leer.
pub(super) fn contar_activas(c: &Conexion) -> Result<i64, ErrorAlmacen> {
    Ok(c.preparar(TOTAL_ACTIVAS)?
        .una(&[], |f| f.entero(0))?
        .unwrap_or(0))
}

/// Memorias activas, el `N` del IDF (`N || 1`: el corpus vacío no divide por cero). Compartido con
/// los puentes del recall (`bridges.js:entityIdf`), que calculan el mismo descuento de ubicuidad.
pub(crate) fn total_de_activas(l: &Lectura<'_>) -> Result<f64, ErrorAlmacen> {
    let n = contar_activas(l.conexion())?;
    Ok(if n == 0 { 1.0 } else { n as f64 })
}

/// IDF con suelo en 0: `log(N / df)` con `df || 1`. Una entidad en una sola memoria pesa lo
/// máximo; un hub, ~0. El logaritmo es el de fdlibm (`ln_como_js`): `Math.log` en Node.
pub(crate) fn idf_por_frecuencia(total: f64, df: Option<i64>) -> f64 {
    let frecuencia = df.filter(|n| *n != 0).unwrap_or(1) as f64;
    ln_como_js(total / frecuencia).max(0.0)
}

/// Forma de display de una entidad, o la propia clave si no hay fila (`disp ? disp.e : r.entity`).
pub(crate) fn display_de(l: &Lectura<'_>, entidad: &str) -> Result<String, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(DISPLAY_DE_ENTIDAD)?
        .una(&[&entidad], |f| Ok(f.texto(0)?.to_owned()))?
        .unwrap_or_else(|| entidad.to_owned()))
}
