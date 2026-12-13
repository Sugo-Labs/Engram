//! Aristas PMI (información mutua puntual) entre memorias que comparten entidad: el refresco
//! completo del grafo (`Graph.refreshPMIGraph`, `Graph.js:479`) y la lectura de los vecinos de una
//! memoria (`Graph.getGraphNeighbors`, `Graph.js:604`).
//!
//! De dónde sale el logaritmo: `calculatePMI` es JavaScript puro (`Graph.js:35-42`, `Math.log`), no
//! SQL. Aquí usa `ln_como_js`, el logaritmo de fdlibm ADOPTADO (el algoritmo de `Math.log` de V8,
//! decisión del dueño del 29/11/2026): da los mismos bits que Node en cualquier sistema, y lo
//! comprueban la prueba de paridad de la propia función y el diferencial sobre el PMI de
//! `memory_edges`. Un logaritmo propio o el del sistema difiere hasta 2 ulp y rompe esa igualdad.
//!
//! Se replica a propósito (§9.2, «se replica a propósito»): las aristas rancias que el refresco no
//! borra (solo purga las de memorias supersedidas, no las de entidades retiradas) y la reescritura
//! de `last_computed`.
//!
//! Puerta pública: [`refrescar_pmi`], [`ResumenPmi`], [`vecinos_del_grafo`] y [`VecinoGrafo`].

use std::collections::HashMap;

use super::entidades::contar_activas;
use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::{definir_fila, CampoFila};
use crate::almacen::sqlite::NumeroJs;
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::error::ErrorAlmacen;
use crate::inferencia::matematicas::ln_como_js;
use crate::json::{objeto, Valor as Json};

/// `#recomputePMIEdges`, limpieza de aristas de memorias supersedidas (`Graph.js:494-498`).
const LIMPIAR_OBSOLETAS: &str = "DELETE FROM memory_edges WHERE memory_id_a IN (SELECT id FROM memories WHERE superseded_by IS NOT NULL) OR memory_id_b IN (SELECT id FROM memories WHERE superseded_by IS NOT NULL)";
/// `#recomputePMIEdges`, marginales: exposiciones de cada memoria activa (`Graph.js:508`).
const RECALLS_DE_ACTIVAS: &str =
    "SELECT id, recall_count FROM memories WHERE superseded_by IS NULL";
/// `#recomputePMIEdges`, co-recall real de un par (`Graph.js:513-515`).
const COCALL_DE_PAR: &str =
    "SELECT cooccurrence_count FROM memory_corecall WHERE memory_id_a = ?1 AND memory_id_b = ?2";
/// `#recomputePMIEdges`, entidades de memorias activas (`Graph.js:518-524`).
const ENTIDADES_ACTIVAS: &str = "SELECT DISTINCT e.entity FROM memory_entities e INNER JOIN memories m ON e.memory_id = m.id WHERE m.superseded_by IS NULL ORDER BY e.entity";
/// `#recomputePMIEdges`, memorias activas con una entidad (`Graph.js:531-537`).
const MEMORIAS_CON_ENTIDAD: &str = "SELECT DISTINCT e.memory_id FROM memory_entities e INNER JOIN memories m ON e.memory_id = m.id WHERE e.entity = ?1 AND m.superseded_by IS NULL ORDER BY e.memory_id";
/// `#recomputePMIEdges`, ¿existe ya la arista? (`Graph.js:559-562`).
const EXISTE_ARISTA: &str =
    "SELECT 1 FROM memory_edges WHERE memory_id_a = ?1 AND memory_id_b = ?2 AND entity = ?3";
/// `#recomputePMIEdges`, actualización de una arista (`Graph.js:565-568`). El contador se FIJA al
/// valor real (idempotente: repetir el lote ya no lo infla, que era el bug).
const ACTUALIZAR_ARISTA: &str = "UPDATE memory_edges SET pmi_score = ?1, cooccurrence_count = ?2, last_computed = ?3 WHERE memory_id_a = ?4 AND memory_id_b = ?5 AND entity = ?6";
/// `#recomputePMIEdges`, alta de una arista (`Graph.js:572-574`).
const INSERTAR_ARISTA: &str = "INSERT INTO memory_edges (memory_id_a, memory_id_b, entity, pmi_score, cooccurrence_count, last_computed) VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
/// `Graph.getGraphNeighbors` (`Graph.js:605-616`). `?1` es la memoria, `?2` el PMI mínimo y `?3` el
/// tope. Sin desempate tras `pmi_score`, como en Node.
const VECINOS_GRAFO: &str = "SELECT CASE WHEN memory_id_a = ?1 THEN memory_id_b ELSE memory_id_a END AS neighbor_id, entity, pmi_score, (SELECT trigger FROM memories WHERE id = CASE WHEN memory_id_a = ?1 THEN memory_id_b ELSE memory_id_a END LIMIT 1) AS bridge_trigger FROM memory_edges WHERE (memory_id_a = ?1 OR memory_id_b = ?1) AND (pmi_score IS NULL OR pmi_score >= ?2) ORDER BY pmi_score DESC NULLS LAST LIMIT ?3";

/// Tope por defecto de `getGraphNeighbors` (`Graph.js:604`).
const TOPE_POR_DEFECTO: f64 = 5.0;
/// PMI mínimo por defecto de `getGraphNeighbors` (`Graph.js:604`).
const PMI_MINIMO_POR_DEFECTO: f64 = -0.5;

/// Lo que devolvía `refreshPMIGraph`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResumenPmi {
    /// Aristas nuevas.
    pub creadas: u64,
    /// Aristas que ya existían y se reescribieron.
    pub actualizadas: u64,
    /// PMI mínimo y máximo de las parejas con PMI calculado; `None` si no hubo ninguno.
    pub rango: Option<(f64, f64)>,
}

impl ResumenPmi {
    /// La forma JSON de Node: `edges_created`, `edges_updated` y `pmi_range`.
    pub fn a_json(&self) -> Json {
        objeto([
            ("edges_created", Json::Numero(self.creadas as f64)),
            ("edges_updated", Json::Numero(self.actualizadas as f64)),
            (
                "pmi_range",
                self.rango.map_or(Json::Nulo, |(min, max)| {
                    objeto([("min", Json::Numero(min)), ("max", Json::Numero(max))])
                }),
            ),
        ])
    }
}

/// `calculatePMI` (`Graph.js:35`): `log(P(A,B) / (P(A) P(B)))`, o `None` si algún término es cero
/// (o no es número: `!x` de JavaScript también atrapa `NaN`) o la razón no es positiva. Las
/// operaciones, en el mismo orden que en Node.
fn calcular_pmi(coocurrencia: f64, cuenta_a: f64, cuenta_b: f64, total: f64) -> Option<f64> {
    let falso = |x: f64| x == 0.0 || x.is_nan();
    if falso(coocurrencia) || falso(cuenta_a) || falso(cuenta_b) || total == 0.0 {
        return None;
    }
    let p_a_y_b = coocurrencia / total;
    let p_a = cuenta_a / total;
    let p_b = cuenta_b / total;
    let razon = p_a_y_b / (p_a * p_b);
    (razon > 0.0).then(|| ln_como_js(razon))
}

/// Recalcula todas las aristas PMI a partir del co-recall real (`Graph.refreshPMIGraph`): purga las
/// de memorias supersedidas y, para cada entidad con al menos dos memorias activas, escribe una
/// arista por pareja `(A < B)` con su PMI (marginales = exposiciones de cada memoria, denominador =
/// total de exposiciones; sin co-recall, `NULL`).
///
/// Todo en un punto de guardado dentro de la transacción del llamador (en Node, una transacción
/// `IMMEDIATE`: sin ella dos servidores apagándose a la vez entrelazaban su borrado y sus altas y
/// dejaban el grafo a medias): o el grafo nuevo completo o el viejo intacto. `ahora` es el
/// `last_computed` de todas las aristas.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla alguna lectura o escritura en SQLite; el grafo anterior queda intacto.
pub fn refrescar_pmi(t: &mut Transaccion<'_>, ahora: i64) -> Result<ResumenPmi, ErrorAlmacen> {
    t.anidada(|t| {
        let c = t.conexion();
        c.preparar(LIMPIAR_OBSOLETAS)?.ejecutar(&[])?;
        // Corpus activo (`Graph.js:500`): el recuento es del dueño del IDF (M4-15 c).
        if contar_activas(c)? == 0 {
            return Ok(ResumenPmi {
                creadas: 0,
                actualizadas: 0,
                rango: None,
            });
        }

        // Marginales. Una celda NULL cuenta 0 (`null ?? 0`); el total se suma en el orden de las
        // filas, como el bucle de Node, porque la suma de `f64` depende del orden.
        let recalls: Vec<(IdMemoria, f64)> = c.preparar(RECALLS_DE_ACTIVAS)?.filas(&[], |f| {
            Ok((
                IdMemoria::leer(f, 0)?,
                f.opcional(1, |f, i| f.numero(i))?.unwrap_or(0.0),
            ))
        })?;
        let mut total_recalls = 0.0;
        let mut por_memoria: HashMap<IdMemoria, f64> = HashMap::with_capacity(recalls.len());
        for (id, cuenta) in recalls {
            total_recalls += cuenta;
            por_memoria.insert(id, cuenta);
        }

        let entidades: Vec<String> = c
            .preparar(ENTIDADES_ACTIVAS)?
            .filas(&[], |f| Ok(f.texto(0)?.to_owned()))?;
        let (mut creadas, mut actualizadas) = (0, 0);
        let mut rango: Option<(f64, f64)> = None;
        for entidad in &entidades {
            let memorias: Vec<IdMemoria> = c
                .preparar(MEMORIAS_CON_ENTIDAD)?
                .filas(&[entidad], |f| IdMemoria::leer(f, 0))?;
            if memorias.len() < 2 {
                continue; // sin pares posibles
            }
            for (i, a) in memorias.iter().enumerate() {
                for b in &memorias[i + 1..] {
                    // `idA >= idB: continue` de Node es inalcanzable aquí: la lista sale ordenada
                    // y sin repetidos, así que `a < b` siempre (el CHECK de la tabla).
                    let (a_js, b_js) = (NumeroJs::from(*a), NumeroJs::from(*b));
                    // Co-ocurrencia = co-recall REAL, no un 1 fijo (que degeneraba en IDF de la
                    // entidad al pasar el mismo conteo como A y como B). Sin co-recall, 0 y PMI NULL.
                    let coocurrencia = c
                        .preparar(COCALL_DE_PAR)?
                        .una(&[&a_js, &b_js], |f| f.numero(0))?
                        .unwrap_or(0.0);
                    let pmi = calcular_pmi(
                        coocurrencia,
                        por_memoria.get(a).copied().unwrap_or(0.0),
                        por_memoria.get(b).copied().unwrap_or(0.0),
                        total_recalls,
                    );
                    if let Some(p) = pmi {
                        rango = Some(rango.map_or((p, p), |(min, max)| (min.min(p), max.max(p))));
                    }
                    let existe = c
                        .preparar(EXISTE_ARISTA)?
                        .una(&[&a_js, &b_js, entidad], |_| Ok(()))?
                        .is_some();
                    let (pmi_js, cooc_js, ahora_js) =
                        (pmi, NumeroJs(coocurrencia), NumeroJs::from(ahora));
                    if existe {
                        c.preparar(ACTUALIZAR_ARISTA)?
                            .ejecutar(&[&pmi_js, &cooc_js, &ahora_js, &a_js, &b_js, entidad])?;
                        actualizadas += 1;
                    } else {
                        c.preparar(INSERTAR_ARISTA)?
                            .ejecutar(&[&a_js, &b_js, entidad, &pmi_js, &cooc_js, &ahora_js])?;
                        creadas += 1;
                    }
                }
            }
        }
        Ok(ResumenPmi {
            creadas,
            actualizadas,
            rango,
        })
    })
}

definir_fila! {
    /// Un vecino por arista PMI (`getGraphNeighbors`).
    VecinoGrafo {
        /// La otra punta de la arista.
        neighbor_id: IdMemoria = "neighbor_id",
        /// La entidad que las une.
        entity: String = "entity",
        /// `NULL` si no hubo co-recall.
        pmi_score: Option<f64> = "pmi_score",
        /// Trigger de la vecina (`NULL` si la fila ya no existe).
        bridge_trigger: Option<String> = "bridge_trigger",
    }
}

/// Vecinos de una memoria por PMI descendente, los `NULL` al final (`Graph.getGraphNeighbors`).
/// `tope` ausente vale 5 y `pmi_minimo` ausente vale -0,5; una arista sin PMI siempre pasa el
/// filtro. Los números se ligan como `REAL`, igual que los `Number` de JavaScript.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn vecinos_del_grafo(
    l: &Lectura<'_>,
    id: IdMemoria,
    tope: Option<f64>,
    pmi_minimo: Option<f64>,
) -> Result<Vec<VecinoGrafo>, ErrorAlmacen> {
    Ok(l.conexion().preparar(VECINOS_GRAFO)?.filas(
        &[
            &NumeroJs::from(id),
            &NumeroJs(pmi_minimo.unwrap_or(PMI_MINIMO_POR_DEFECTO)),
            &NumeroJs(tope.unwrap_or(TOPE_POR_DEFECTO)),
        ],
        VecinoGrafo::de_fila,
    )?)
}
