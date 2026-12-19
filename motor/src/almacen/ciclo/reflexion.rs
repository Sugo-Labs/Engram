//! Reflexión: propone clusters densos de memorias (componentes conexos por búsqueda en anchura
//! sobre el grafo de vecinos más próximos) para que una persona decida qué consolidar
//! (`Lifecycle.reflect`, `Lifecycle.js:306`). Lote offline de mantenimiento: el juez es humano.
//!
//! DA-12 (aprobada por el dueño el 29/11/2026, fallo F-12 de Node): solo son candidatas las
//! memorias activas CON vector de trigger. `Lifecycle.reflect` tomaba como candidatas TODAS las
//! activas (`Lifecycle.js:316-350`), también las que no lo tienen a propósito (preferencias y
//! handoffs, que `NON_EMBEDDED_TYPES` deja fuera del espacio de vecinos y no se pueden agrupar por
//! parecido), y para cada una pedía los vecinos de su vector guardado: con una sin vector,
//! sqlite-vec lanza [`MENSAJE_SIN_VECTOR`] y en un corpus real la reflexión de Node falla SIEMPRE.
//! Con todas las candidatas con vector el resultado es idéntico al de Node.
//!
//! Vecinos (decisión 7 a del dueño, con DA-8 desde la 5.1.0): se piden `neighbors_per_node`
//! vecinos del vector guardado (que incluyen al propio nodo) ENTRE LAS VIVAS: las supersedidas ya no
//! ocupan puestos del corte (Node cortaba primero y las tiraba después, y un cluster podía no
//! formarse por una gemela supersedida). El resto del filtrado sigue DESPUÉS, como en Node: se
//! descarta el propio nodo, lo que no es candidata (p. ej. fuera de `since`) y lo que queda por
//! debajo del umbral. El orden de inserción de las
//! adyacencias y el de la cola de la búsqueda en anchura se replican porque deciden el desempate
//! del topic dominante.
//!
//! Puerta pública: [`reflexionar`], [`OpcionesReflexion`], [`ResultadoReflexion`], [`Cluster`],
//! y [`MENSAJE_SIN_VECTOR`].

use std::collections::{HashMap, HashSet, VecDeque};

use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::definir_fila;
use crate::almacen::sqlite::NumeroJs;
use crate::almacen::transaccion::Lectura;
use crate::almacen::vivas::Vivas;
use crate::almacen::Espacio;
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Valor as Json};

/// `Lifecycle.reflect`, candidatas (`Lifecycle.js:316-327`). Node arma la sentencia con un `AND`
/// añadido si hay `since`; aquí es una sola con el filtro opcional (§3.5 de la especificación). Se
/// quitan `lesson` y `effective_at`, que Node lee y no usa.
const CANDIDATAS: &str = "SELECT id, trigger, topic, importance FROM memories WHERE superseded_by IS NULL AND (?1 IS NULL OR COALESCE(last_recalled_at, created_at) >= ?1)";

/// El error de sqlite-vec que Node lanza al buscar los vecinos de una memoria sin vector
/// (`MATCH (SELECT embedding ...)` con una consulta nula), con el texto EXACTO que da la
/// 0.1.9 (medido con el generador del arnés). El arnés diferencial reconoce DA-12 solo por este
/// texto.
pub const MENSAJE_SIN_VECTOR: &str = "Query vector on the \"embedding\" column is invalid: Input must have type BLOB (compact format) or TEXT (JSON), found NULL";

/// Mínimo de candidatas por defecto (`Lifecycle.js:309`).
pub const TAMANO_MINIMO_POR_DEFECTO: usize = 3;
/// Umbral por defecto cuando no hay umbrales orgánicos (`Lifecycle.js:312`).
pub const UMBRAL_POR_DEFECTO: f64 = 0.91;
/// Vecinos por nodo por defecto (`Lifecycle.js:313`).
pub const VECINOS_POR_NODO_POR_DEFECTO: usize = 20;
/// Tope de clusters devueltos por defecto (`Lifecycle.js:314`).
pub const MAX_CLUSTERS_POR_DEFECTO: usize = 10;

/// Opciones de [`reflexionar`]. El umbral lo resuelve el llamador (en Node, el orgánico F6 del
/// backend activo si está activado y, si no, 0,91).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpcionesReflexion {
    /// Solo memorias con actividad (`last_recalled_at` o `created_at`) desde este instante.
    /// Un valor no finito se ignora, como `Number.isFinite` en Node.
    pub desde: Option<f64>,
    /// Tamaño mínimo de un cluster (y de candidatas).
    pub tamano_minimo: usize,
    /// Coseno mínimo para que dos memorias sean vecinas.
    pub umbral: f64,
    /// Vecinos que se piden por nodo (incluido el propio).
    pub vecinos_por_nodo: usize,
    /// Máximo de clusters devueltos.
    pub max_clusters: usize,
}

impl Default for OpcionesReflexion {
    fn default() -> Self {
        OpcionesReflexion {
            desde: None,
            tamano_minimo: TAMANO_MINIMO_POR_DEFECTO,
            umbral: UMBRAL_POR_DEFECTO,
            vecinos_por_nodo: VECINOS_POR_NODO_POR_DEFECTO,
            max_clusters: MAX_CLUSTERS_POR_DEFECTO,
        }
    }
}

definir_fila! {
    solo_lectura
    /// Una candidata de la reflexión.
    Candidata {
        id: IdMemoria = "id",
        trigger: String = "trigger",
        topic: Option<String> = "topic",
        importance: Option<f64> = "importance",
    }
}

/// La memoria ancla de un cluster: la de mayor importancia (a igualdad, el menor id).
#[derive(Debug, Clone, PartialEq)]
pub struct Ancla {
    /// Identificador de la memoria ancla.
    pub id: IdMemoria,
    /// Trigger completo del ancla.
    pub trigger: String,
    /// Importancia guardada; `None` si no tiene.
    pub importance: Option<f64>,
}

/// Un cluster propuesto.
#[derive(Debug, Clone, PartialEq)]
pub struct Cluster {
    /// Número de miembros.
    pub tamano: usize,
    /// Ids de los miembros, ascendentes.
    pub ids: Vec<IdMemoria>,
    /// El topic más frecuente (`(sin topic)` para los nulos); en un empate, el primero visto.
    pub topic_dominante: String,
    /// Memoria que representa al cluster.
    pub ancla: Ancla,
}

/// Lo que devolvía `reflect`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultadoReflexion {
    /// Clusters propuestos, ya ordenados.
    pub clusters: Vec<Cluster>,
    /// Memorias que entraron como candidatas a agruparse.
    pub total_candidatas: usize,
    /// Clusters detectados, contados antes de cualquier recorte.
    pub total_clusters_detectados: usize,
    /// El filtro `since` tal como llegó (también si no era finito: se devuelve, no se aplica).
    pub desde: Option<f64>,
    /// Solo con candidatas por debajo del mínimo.
    pub mensaje: Option<String>,
}

impl ResultadoReflexion {
    /// La forma JSON de Node: `clusters` y `stats`.
    pub fn a_json(&self) -> Json {
        let clusters = self
            .clusters
            .iter()
            .map(|c| {
                objeto([
                    ("size", Json::Numero(c.tamano as f64)),
                    (
                        "ids",
                        Json::Lista(c.ids.iter().map(|i| i.a_json()).collect()),
                    ),
                    ("topic_dominante", Json::Texto(c.topic_dominante.clone())),
                    (
                        "anchor",
                        objeto([
                            ("id", c.ancla.id.a_json()),
                            ("trigger", Json::Texto(c.ancla.trigger.clone())),
                            (
                                "importance",
                                c.ancla.importance.map_or(Json::Nulo, Json::Numero),
                            ),
                        ]),
                    ),
                ])
            })
            .collect();
        let mut stats = crate::json::Objeto::new();
        stats.insertar(
            "total_candidates",
            Json::Numero(self.total_candidatas as f64),
        );
        stats.insertar(
            "total_clusters_detected",
            Json::Numero(self.total_clusters_detectados as f64),
        );
        stats.insertar("since", self.desde.map_or(Json::Nulo, Json::Numero));
        if let Some(m) = &self.mensaje {
            stats.insertar("message", Json::Texto(m.clone()));
        }
        objeto([
            ("clusters", Json::Lista(clusters)),
            ("stats", Json::Objeto(stats)),
        ])
    }
}

/// Las candidatas: activas (y con actividad desde `desde`) que tienen vector de trigger (DA-12).
fn candidatas(l: &Lectura<'_>, desde: Option<f64>) -> Result<Vec<Candidata>, ErrorAlmacen> {
    let desde = desde.filter(|d| d.is_finite());
    let mut filas = l
        .conexion()
        .preparar(CANDIDATAS)?
        .filas(&[&desde.map(NumeroJs)], Candidata::de_fila)?;
    filas.retain(|c| l.vector(Espacio::Trigger, c.id).is_some());
    Ok(filas)
}

/// Conjunto que conserva el orden de inserción (el `Set` de JavaScript): el orden de las
/// adyacencias decide el de la cola de la búsqueda en anchura.
#[derive(Default)]
struct ConjuntoOrdenado {
    orden: Vec<IdMemoria>,
    miembros: HashSet<IdMemoria>,
}

impl ConjuntoOrdenado {
    fn anadir(&mut self, id: IdMemoria) {
        if self.miembros.insert(id) {
            self.orden.push(id);
        }
    }
}

/// Propone clusters densos de memorias activas (`Lifecycle.reflect`). Ver la cabecera del módulo.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura de las candidatas o de los miembros de un cluster en
/// SQLite.
pub fn reflexionar(
    l: &Lectura<'_>,
    o: &OpcionesReflexion,
) -> Result<ResultadoReflexion, ErrorAlmacen> {
    let candidatas = candidatas(l, o.desde)?;
    if candidatas.len() < o.tamano_minimo {
        return Ok(ResultadoReflexion {
            clusters: Vec::new(),
            total_candidatas: candidatas.len(),
            total_clusters_detectados: 0,
            desde: o.desde,
            mensaje: Some(format!(
                "corpus insuficiente: {} candidatas, mínimo {}",
                candidatas.len(),
                o.tamano_minimo
            )),
        });
    }

    let es_candidata: HashSet<IdMemoria> = candidatas.iter().map(|c| c.id).collect();
    let mut adyacencia: HashMap<IdMemoria, ConjuntoOrdenado> = candidatas
        .iter()
        .map(|c| (c.id, ConjuntoOrdenado::default()))
        .collect();
    let vivas = Vivas::de(l)?;
    for c in &candidatas {
        for n in vivas.vecinos_de(l, c.id, o.vecinos_por_nodo)? {
            // Las supersedidas ya no ocupan puestos del corte (DA-8, `Vivas`). El propio nodo sale
            // del `JOIN` de Node y lo que no es candidata (p. ej. fuera de `since`) cae DESPUÉS de
            // los `k`, como en Node.
            if n.id == c.id {
                continue;
            }
            // DA-2: `distance` de sqlite-vec es el f32 convertido a double; aquí el mismo f32.
            let sim = 1.0 - f64::from(n.distancia);
            if sim < o.umbral || !es_candidata.contains(&n.id) {
                continue;
            }
            if let Some(a) = adyacencia.get_mut(&c.id) {
                a.anadir(n.id);
            }
            if let Some(a) = adyacencia.get_mut(&n.id) {
                a.anadir(c.id);
            }
        }
    }

    // Componentes conexos. `visited` se mira al SACAR de la cola, no al meter: la cola puede llevar
    // repetidos y un nodo se visita la primera vez que sale, como en Node.
    let mut visitados: HashSet<IdMemoria> = HashSet::new();
    let mut crudos: Vec<Vec<IdMemoria>> = Vec::new();
    for c in &candidatas {
        if visitados.contains(&c.id) {
            continue;
        }
        let mut cola: VecDeque<IdMemoria> = VecDeque::from([c.id]);
        let mut cluster: Vec<IdMemoria> = Vec::new();
        while let Some(id) = cola.pop_front() {
            if !visitados.insert(id) {
                continue;
            }
            cluster.push(id);
            if let Some(a) = adyacencia.get(&id) {
                for vecina in &a.orden {
                    if !visitados.contains(vecina) {
                        cola.push_back(*vecina);
                    }
                }
            }
        }
        if cluster.len() >= o.tamano_minimo {
            crudos.push(cluster);
        }
    }

    let por_id: HashMap<IdMemoria, &Candidata> = candidatas.iter().map(|c| (c.id, c)).collect();
    let mut clusters: Vec<Cluster> = crudos
        .iter()
        .filter_map(|ids| {
            let miembros: Vec<&Candidata> =
                ids.iter().filter_map(|i| por_id.get(i).copied()).collect();
            let ancla = ancla_de(&miembros)?;
            let mut ordenados: Vec<IdMemoria> = miembros.iter().map(|m| m.id).collect();
            ordenados.sort_unstable();
            Some(Cluster {
                tamano: miembros.len(),
                ids: ordenados,
                topic_dominante: topic_dominante(&miembros),
                ancla,
            })
        })
        .collect();
    clusters.sort_by_key(|c| std::cmp::Reverse(c.tamano)); // estable, como `Array.prototype.sort`
    clusters.truncate(o.max_clusters);
    Ok(ResultadoReflexion {
        clusters,
        total_candidatas: candidatas.len(),
        total_clusters_detectados: crudos.len(),
        desde: o.desde,
        mensaje: None,
    })
}

/// El topic más frecuente de los miembros; en un empate, el primero que apareció (la ordenación
/// estable de las entradas del `Map` en Node). Los nulos cuentan como `(sin topic)`.
fn topic_dominante(miembros: &[&Candidata]) -> String {
    let mut cuentas: Vec<(&str, usize)> = Vec::new();
    for m in miembros {
        let t = m.topic.as_deref().unwrap_or("(sin topic)");
        match cuentas.iter_mut().find(|(k, _)| *k == t) {
            Some((_, n)) => *n += 1,
            None => cuentas.push((t, 1)),
        }
    }
    let mut mejor: Option<(&str, usize)> = None;
    for (t, n) in cuentas {
        if mejor.is_none_or(|(_, m)| n > m) {
            mejor = Some((t, n));
        }
    }
    mejor.map(|(t, _)| t.to_owned()).unwrap_or_default()
}

/// La de mayor importancia y, a igualdad, la de menor id (`(b.importance - a.importance) ||
/// (a.id - b.id)`: una importancia nula resta como 0).
fn ancla_de(miembros: &[&Candidata]) -> Option<Ancla> {
    let importancia = |c: &Candidata| c.importance.unwrap_or(0.0);
    let mut mejor: Option<&Candidata> = None;
    for m in miembros {
        mejor = match mejor {
            None => Some(m),
            Some(b) if importancia(m) > importancia(b) => Some(m),
            Some(b) if importancia(m) == importancia(b) && m.id < b.id => Some(m),
            otro => otro,
        };
    }
    mejor.map(|m| Ancla {
        id: m.id,
        trigger: m.trigger.clone(),
        importance: m.importance,
    })
}
