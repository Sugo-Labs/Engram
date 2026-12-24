//! Aristas SEMÁNTICAS (trigger contra trigger, entre dominios): reconstruirlas
//! (`Graph.buildSemanticEdges`, `Graph.js:357`) y leer los vecinos que dan
//! (`Graph.getSemanticNeighbors`, `Graph.js:430`).
//!
//! Qué cambia frente a Node (catálogo DA de la especificación §9.2):
//! - DA-4 (F-3): Node hace `DELETE FROM memory_semantic_edges` (`Graph.js:371`) ANTES y FUERA de la
//!   transacción que las vuelve a crear (`Graph.js:400-412`): un corte a mitad dejaba la tabla
//!   vacía hasta el siguiente cierre del demonio. Aquí el borrado y la reconstrucción son una
//!   sola unidad (punto de guardado dentro de la transacción del llamador): o el tejido nuevo
//!   completo o el viejo intacto.
//! - DA-1: los vecinos de un nodo salen por `(distancia, id)`; los empates exactos que en Node
//!   dependían del hueco del vector en `vec0` ya no. Solo se nota con vectores idénticos.
//!
//! - DA-8 (aplicada aquí, solo a las aristas semánticas; 5.1.0): las supersedidas se descartan ANTES
//!   del corte de los `k` vecinos, no después. Node cortaba primero (`k = max_per_node + 1`, que
//!   incluye al propio nodo) y filtraba lo no activo sobre esos `k`; el motor lo copiaba por paridad
//!   (decisión 7 a del dueño). Causa raíz del defecto: una memoria muy corregida tiene gemelas
//!   supersedidas casi idénticas que ocupan los primeros puestos del corte y, ya descartadas, la
//!   memoria (y las vivas que la rodean) se quedaba con menos de `max_per_node` aristas de las que
//!   le tocaban. Ahora el índice solo ofrece los nodos de esta pasada (activas con vector): cada
//!   memoria recibe hasta `max_per_node` vecinas VIVAS por encima del umbral. Ni `k` ni el umbral
//!   cambian. La regla («vivas antes del corte») vive en `almacen::vivas`, que comparten los
//!   candidatos del recall, las contradicciones y la reflexión. Los demás filtros (topic, sector,
//!   fechas, etc.) siguen cayendo DESPUÉS del corte, como en Node.
//!
//! Puerta pública: [`reconstruir_aristas_semanticas`], [`calcular_aristas_semanticas`],
//! [`escribir_aristas_semanticas`], [`AristasCalculadas`], [`ResumenAristas`],
//! [`MAX_VECINOS_POR_NODO`], [`vecinos_semanticos`] y [`VecinoSemantico`].

use std::collections::HashSet;

use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::{ids_json, CampoFila};
use crate::almacen::sqlite::NumeroJs;
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::almacen::vectores::Vecino;
use crate::almacen::vivas::{CopiaDeVivas, Vivas};
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Valor as Json};

/// `Graph.buildSemanticEdges`, vaciado previo (`Graph.js:371`).
const BORRAR_ARISTAS: &str = "DELETE FROM memory_semantic_edges";
/// `Graph.buildSemanticEdges`, alta de una arista (`Graph.js:393`). `INSERT OR IGNORE`: la pareja
/// aparece desde sus dos extremos y solo cuenta la primera.
const INSERTAR_ARISTA: &str = "INSERT OR IGNORE INTO memory_semantic_edges (memory_id_a, memory_id_b, similarity, last_computed) VALUES (?1, ?2, ?3, ?4)";
/// `Graph.getSemanticNeighbors` (`Graph.js:436-446`). `?1` son las semillas.
const VECINOS_SEMANTICOS: &str = "SELECT s.id AS id, MAX(s.sim) AS sim FROM (SELECT memory_id_b AS id, similarity AS sim FROM memory_semantic_edges WHERE memory_id_a IN (SELECT value FROM json_each(?1)) UNION ALL SELECT memory_id_a AS id, similarity AS sim FROM memory_semantic_edges WHERE memory_id_b IN (SELECT value FROM json_each(?1))) s JOIN memories m ON m.id = s.id WHERE m.superseded_by IS NULL GROUP BY s.id ORDER BY sim DESC";

/// Vecinos máximos por nodo al retejer (`max_per_node` de Node).
pub const MAX_VECINOS_POR_NODO: usize = 10;

/// Tope por defecto de vecinos devueltos (`Graph.js:433`).
const LIMITE_POR_DEFECTO: i64 = 3;

/// Lo que devolvía `buildSemanticEdges`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResumenAristas {
    /// Aristas nuevas escritas (cada pareja cuenta una vez).
    pub aristas: u64,
    /// Nodos recorridos (activas con vector de trigger).
    pub nodos: usize,
    /// Similitud mínima y máxima de las aristas escritas; `None` si no hubo ninguna.
    pub rango: Option<(f64, f64)>,
}

impl ResumenAristas {
    /// La forma JSON de Node: `edges`, `nodes` y `sim_range` (`null` o `{min, max}`).
    pub fn a_json(&self) -> Json {
        objeto([
            ("edges", Json::Numero(self.aristas as f64)),
            ("nodes", Json::Numero(self.nodos as f64)),
            (
                "sim_range",
                self.rango.map_or(Json::Nulo, |(min, max)| {
                    objeto([("min", Json::Numero(min)), ("max", Json::Numero(max))])
                }),
            ),
        ])
    }
}

/// Reconstruye las aristas semánticas: para cada memoria activa con vector de trigger, sus
/// `max_por_nodo` vecinos trigger-trigger con coseno de al menos `umbral`, sin puerta de topic ni
/// de entidad (entre dominios). Lote idempotente: borra y reescribe. `ahora` es el `last_computed`
/// de las aristas.
///
/// Calcula y escribe en la misma transacción. Quien no pueda retener el almacén mientras calcula usa
/// [`calcular_aristas_semanticas`] y [`escribir_aristas_semanticas`].
///
/// `umbral` lo resuelve el llamador (en Node, el corte del backend sellado en `corpus_meta`, que es
/// de CORRECCIÓN y no de preferencia: un 0,82 de e5 sobre vectores de qwen colapsa el grafo).
///
/// # Errors
/// [`ErrorAlmacen::Regla`] si `umbral` no es finito (antes de tocar nada); los fallos de SQLite o
/// del índice, que conservan las aristas viejas.
pub fn reconstruir_aristas_semanticas(
    t: &mut Transaccion<'_>,
    umbral: f64,
    max_por_nodo: usize,
    ahora: i64,
) -> Result<ResumenAristas, ErrorAlmacen> {
    // Nodos de `Graph.buildSemanticEdges` (`Graph.js:373-378`): las vivas (ver `vivas`), que son
    // también las únicas vecinas admisibles, filtradas ANTES del corte (DA-8, cabecera).
    let vivas = Vivas::de(&t.lectura())?;
    let calculadas = {
        let l = t.lectura();
        let vecinos_de = |id, k| vivas.vecinos_de(&l, id, k);
        calcular(vivas.ids(), vecinos_de, umbral, max_por_nodo, &|| true)?
    };
    escribir(t, &calculadas.unwrap_or_default(), &vivas, ahora)
}

/// Aristas ya calculadas y sin escribir.
#[derive(Default)]
pub struct AristasCalculadas {
    /// Cada pareja `(menor, mayor)` con su similitud, en el orden en que se encontró; puede repetirse
    /// si sale desde sus dos extremos.
    parejas: Vec<(IdMemoria, IdMemoria, f64)>,
    nodos: usize,
}

/// Dueño único de qué pareja es arista: las `max_por_nodo` vecinas de cada id que llegan a `umbral`.
/// `None` si `seguir`, que se consulta en cada nodo, dice que no antes de acabar.
fn calcular(
    ids: &[IdMemoria],
    vecinos_de: impl Fn(IdMemoria, usize) -> Result<Vec<Vecino>, ErrorAlmacen>,
    umbral: f64,
    max_por_nodo: usize,
    seguir: &dyn Fn() -> bool,
) -> Result<Option<AristasCalculadas>, ErrorAlmacen> {
    // Con un umbral NaN ninguna pareja pasaría el corte y la escritura dejaría el grafo vacío.
    if !umbral.is_finite() {
        return Err(ErrorAlmacen::regla(format!(
            "aristas semánticas: el umbral {} no es un número finito",
            crate::json::numero_a_texto(umbral)
        )));
    }
    let mut parejas = Vec::new();
    for id in ids {
        if !seguir() {
            return Ok(None);
        }
        // `k = max_per_node + 1`: la búsqueda incluye al propio nodo (también es viva) y se
        // descarta abajo; el `+ 1` es justo lo que le reserva su puesto.
        // `saturating_add`: un `max_por_nodo` de `usize::MAX` es «todos», no un pánico.
        for n in vecinos_de(*id, max_por_nodo.saturating_add(1))? {
            // DA-2: `distance` de sqlite-vec es el f32 convertido a double; aquí el mismo f32.
            let sim = 1.0 - f64::from(n.distancia);
            if n.id != *id && sim >= umbral {
                parejas.push((*id.min(&n.id), *id.max(&n.id), sim));
            }
        }
    }
    Ok(Some(AristasCalculadas {
        parejas,
        nodos: ids.len(),
    }))
}

/// Calcula las aristas sobre una copia, sin tocar el almacén: es la parte larga y no debe retenerlo.
/// `None` si `seguir`, que se consulta en cada nodo, dice que no antes de acabar.
///
/// # Errors
/// [`ErrorAlmacen::Regla`] si `umbral` no es finito; el del índice si un vector no es válido.
pub fn calcular_aristas_semanticas(
    copia: &CopiaDeVivas,
    umbral: f64,
    max_por_nodo: usize,
    seguir: &dyn Fn() -> bool,
) -> Result<Option<AristasCalculadas>, ErrorAlmacen> {
    let vecinos_de = |id, k| copia.vecinos_de(id, k);
    calcular(copia.ids(), vecinos_de, umbral, max_por_nodo, seguir)
}

/// Sustituye las aristas guardadas por las calculadas. `ahora` es su `last_computed`.
///
/// Omite las parejas con un extremo que ya no esté vivo: entre el cálculo y la escritura una memoria
/// puede borrarse (la clave ajena haría fallar el lote entero) o ser sustituida.
///
/// # Errors
/// Los de SQLite, que deshacen el punto de guardado y conservan las aristas viejas.
pub fn escribir_aristas_semanticas(
    t: &mut Transaccion<'_>,
    calculadas: &AristasCalculadas,
    ahora: i64,
) -> Result<ResumenAristas, ErrorAlmacen> {
    let vivas = Vivas::de(&t.lectura())?;
    escribir(t, calculadas, &vivas, ahora)
}

fn escribir(
    t: &mut Transaccion<'_>,
    calculadas: &AristasCalculadas,
    vivas: &Vivas,
    ahora: i64,
) -> Result<ResumenAristas, ErrorAlmacen> {
    // Un solo punto de guardado para el vaciado Y la reconstrucción (DA-4, F-3).
    t.anidada(|t| {
        let c = t.conexion();
        c.preparar(BORRAR_ARISTAS)?.ejecutar(&[])?;
        let mut aristas = 0;
        let mut rango: Option<(f64, f64)> = None;
        for &(a, b, sim) in &calculadas.parejas {
            if !(vivas.contiene(a) && vivas.contiene(b)) {
                continue;
            }
            let cambios = c.preparar(INSERTAR_ARISTA)?.ejecutar(&[
                &NumeroJs::from(a),
                &NumeroJs::from(b),
                &sim,
                &NumeroJs::from(ahora),
            ])?;
            if cambios > 0 {
                aristas += 1;
                rango = Some(rango.map_or((sim, sim), |(min, max)| (min.min(sim), max.max(sim))));
            }
        }
        Ok(ResumenAristas {
            aristas,
            nodos: calculadas.nodos,
            rango,
        })
    })
}

/// Un vecino por arista semántica.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VecinoSemantico {
    /// La memoria vecina (activa).
    pub id: IdMemoria,
    /// Similitud de la arista que lo trae (la mayor, si llega por varias semillas).
    pub similitud: f64,
}

impl VecinoSemantico {
    /// La forma JSON de Node: `id` y `bridge_similarity`.
    pub fn a_json(&self) -> Json {
        objeto([
            ("id", self.id.a_json()),
            ("bridge_similarity", Json::Numero(self.similitud)),
        ])
    }
}

/// Vecinos por arista semántica de un conjunto de semillas, por similitud descendente
/// (`Graph.getSemanticNeighbors`): gemelo de los vecinos por entidad, pero el puente es la
/// similitud trigger-trigger. Solo memorias activas; `excluir` y las propias semillas quedan
/// fuera. `limite` ausente, cero o negativo vale 3.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn vecinos_semanticos(
    l: &Lectura<'_>,
    semillas: &[IdMemoria],
    limite: Option<i64>,
    excluir: &[IdMemoria],
) -> Result<Vec<VecinoSemantico>, ErrorAlmacen> {
    if semillas.is_empty() {
        return Ok(Vec::new());
    }
    let limite = usize::try_from(limite.filter(|n| *n > 0).unwrap_or(LIMITE_POR_DEFECTO))
        .unwrap_or(usize::MAX);
    let excluidas: HashSet<IdMemoria> = excluir.iter().chain(semillas).copied().collect();
    let filas = l
        .conexion()
        .preparar(VECINOS_SEMANTICOS)?
        .filas(&[&ids_json(semillas)?], |f| {
            Ok(VecinoSemantico {
                id: IdMemoria::leer(f, 0)?,
                similitud: f.numero(1)?,
            })
        })?;
    Ok(filas
        .into_iter()
        .filter(|v| !excluidas.contains(&v.id))
        .take(limite)
        .collect())
}
