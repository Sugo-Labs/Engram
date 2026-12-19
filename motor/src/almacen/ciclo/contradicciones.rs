//! Detección de contradicciones: pares de memorias activas del MISMO topic con trigger muy
//! parecido y sin supersesión entre sí, o sea, refinamientos huérfanos (`Lifecycle.findContradictions`,
//! `Lifecycle.js:426`). Solo señaliza; el juez es una persona. Lote offline (`cleanup`).
//!
//! REPRODUCE A PROPÓSITO LA PARTE DE TOPIC DEL FALLO F-10 DE NODE: Node pide los vecinos de cada
//! memoria a TODO el corpus con `k = tamaño del grupo - 1` y filtra el topic DESPUÉS
//! (`Lifecycle.js:469`), así que solo encuentra los pares cuyo vecino global más próximo es del
//! mismo topic. Filtrar el topic antes cambiaría qué pares se señalan a una persona, y no está
//! decidido: se queda el mismo `k` y el mismo filtrado posterior.
//!
//! LO QUE SÍ SE ARREGLA (DA-8, 5.1.0): las supersedidas se excluyen ANTES del corte de los `k`
//! ([`crate::almacen::vivas::Vivas`]). Antes una gemela supersedida casi idéntica ocupaba el puesto
//! de la vecina viva y el par no salía aunque hubiera cupo.
//!
//! Los desempates (DA-1) van por id ascendente en los vecinos: solo se nota con vectores
//! idénticos, y entonces puede cambiar el orden de inserción de los pares y el de los empates de
//! similitud en el resultado.
//!
//! Puerta pública: [`buscar_contradicciones`], [`OpcionesContradicciones`],
//! [`ResultadoContradicciones`], [`ParContradictorio`] y [`ExtremoPar`].

use std::collections::{HashMap, HashSet};

use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::definir_fila;
use crate::almacen::transaccion::Lectura;
use crate::almacen::vivas::Vivas;
use crate::compat_js::iso_desde_ms;
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Valor as Json};

/// `Lifecycle.findContradictions`, candidatas (`Lifecycle.js:433-441`): activas con topic no vacío
/// y vector de trigger, por topic y antigüedad. El `JOIN` es ahora con `memory_vectors_trigger`.
/// Se quita `superseded_by`, que Node lee y no usa.
const CANDIDATAS: &str = "SELECT m.id, m.trigger, m.topic, m.importance, m.created_at FROM memories m JOIN memory_vectors_trigger v ON m.id = v.memory_id WHERE m.superseded_by IS NULL AND m.topic IS NOT NULL AND m.topic != '' ORDER BY m.topic, m.created_at ASC, m.id ASC";

/// Umbral por defecto cuando no hay umbrales orgánicos (`Lifecycle.js:430`).
pub const UMBRAL_POR_DEFECTO: f64 = 0.85;
/// Tope de pares por defecto (`Lifecycle.js:431`).
pub const MAX_PARES_POR_DEFECTO: usize = 50;

/// Opciones de [`buscar_contradicciones`]. El umbral lo resuelve el llamador (en Node, el orgánico
/// F6 del backend activo si está activado y, si no, 0,85).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OpcionesContradicciones {
    /// Coseno mínimo trigger-trigger.
    pub umbral: f64,
    /// Máximo de pares devueltos.
    pub max_pares: usize,
}

impl Default for OpcionesContradicciones {
    fn default() -> Self {
        OpcionesContradicciones {
            umbral: UMBRAL_POR_DEFECTO,
            max_pares: MAX_PARES_POR_DEFECTO,
        }
    }
}

definir_fila! {
    solo_lectura
    /// Una candidata.
    Candidata {
        id: IdMemoria = "id",
        trigger: String = "trigger",
        topic: String = "topic",
        importance: Option<f64> = "importance",
        created_at: i64 = "created_at",
    }
}

/// Un extremo de un par.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtremoPar {
    /// Identificador de la memoria.
    pub id: IdMemoria,
    /// Trigger completo.
    pub trigger: String,
    /// Instante de creación (ms epoch).
    pub created_at: i64,
    /// Importancia guardada; `None` si no tiene.
    pub importance: Option<f64>,
}

impl ExtremoPar {
    fn de(c: &Candidata) -> ExtremoPar {
        ExtremoPar {
            id: c.id,
            trigger: c.trigger.clone(),
            created_at: c.created_at,
            importance: c.importance,
        }
    }

    fn a_json(&self) -> Json {
        objeto([
            ("id", self.id.a_json()),
            ("trigger", Json::Texto(self.trigger.clone())),
            ("created_at", Json::Numero(self.created_at as f64)),
            ("created_at_iso", Json::Texto(iso_desde_ms(self.created_at))),
            (
                "importance",
                self.importance.map_or(Json::Nulo, Json::Numero),
            ),
        ])
    }
}

/// Un par candidato a contradicción.
#[derive(Debug, Clone, PartialEq)]
pub struct ParContradictorio {
    /// Topic exacto que comparten las dos memorias.
    pub topic: String,
    /// Similitud coseno entre sus triggers.
    pub similitud: f64,
    /// La más antigua (a igualdad de `created_at`, la de menor id).
    pub mas_vieja: ExtremoPar,
    /// La más reciente del par.
    pub mas_nueva: ExtremoPar,
}

/// Lo que devolvía `findContradictions`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultadoContradicciones {
    /// Pares ordenados por similitud descendente y recortados al máximo pedido.
    pub pares: Vec<ParContradictorio>,
    /// Memorias activas examinadas.
    pub total_escaneadas: usize,
    /// Topics con al menos dos memorias (los únicos que pueden dar pares).
    pub topics_con_varias: usize,
    /// Umbral de similitud aplicado.
    pub umbral: f64,
    /// Pares que superaron el umbral, contados antes de recortar al máximo.
    pub total_pares_detectados: usize,
}

impl ResultadoContradicciones {
    /// La forma JSON de Node: `pairs` y `stats`.
    pub fn a_json(&self) -> Json {
        let pares = self
            .pares
            .iter()
            .map(|p| {
                objeto([
                    ("topic", Json::Texto(p.topic.clone())),
                    ("similarity", Json::Numero(p.similitud)),
                    ("older", p.mas_vieja.a_json()),
                    ("newer", p.mas_nueva.a_json()),
                ])
            })
            .collect();
        objeto([
            ("pairs", Json::Lista(pares)),
            (
                "stats",
                objeto([
                    ("total_scanned", Json::Numero(self.total_escaneadas as f64)),
                    (
                        "topics_with_multiple",
                        Json::Numero(self.topics_con_varias as f64),
                    ),
                    ("similarity_threshold", Json::Numero(self.umbral)),
                    (
                        "total_pairs_detected",
                        Json::Numero(self.total_pares_detectados as f64),
                    ),
                ]),
            ),
        ])
    }
}

/// Busca pares de memorias activas del mismo topic con trigger muy parecido (`findContradictions`).
/// Ver la cabecera del módulo para el fallo F-10 que reproduce.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura de las candidatas en SQLite.
pub fn buscar_contradicciones(
    l: &Lectura<'_>,
    o: &OpcionesContradicciones,
) -> Result<ResultadoContradicciones, ErrorAlmacen> {
    let candidatas = l
        .conexion()
        .preparar(CANDIDATAS)?
        .filas(&[], Candidata::de_fila)?;

    // Grupos por topic en orden de primera aparición (el `Map` de Node); con los topics ya
    // ordenados en SQL cada grupo es contiguo.
    let mut indice_de_topic: HashMap<&str, usize> = HashMap::new();
    let mut grupos: Vec<Vec<usize>> = Vec::new();
    for (i, c) in candidatas.iter().enumerate() {
        let g = *indice_de_topic.entry(c.topic.as_str()).or_insert_with(|| {
            grupos.push(Vec::new());
            grupos.len() - 1
        });
        grupos[g].push(i);
    }
    let con_varias: Vec<&Vec<usize>> = grupos.iter().filter(|g| g.len() >= 2).collect();
    let por_id: HashMap<IdMemoria, &Candidata> = candidatas.iter().map(|c| (c.id, c)).collect();

    let vivas = Vivas::de(l)?;
    let mut vistos: HashSet<(IdMemoria, IdMemoria)> = HashSet::new();
    let mut pares: Vec<ParContradictorio> = Vec::new();
    for grupo in &con_varias {
        // `k = tamaño del grupo - 1` sobre TODO el corpus (F-10).
        let k = grupo.len() - 1;
        for i in *grupo {
            let c = &candidatas[*i];
            for n in vivas.vecinos_de(l, c.id, k)? {
                // Las supersedidas ya no ocupan puestos del corte (DA-8, `Vivas`). El resto de los
                // filtros de Node van en el `JOIN` y se aplican DESPUÉS de los `k`: no es el
                // propio, es candidata (activa con topic) y es del MISMO topic (`m.topic = ?`:
                // igualdad binaria, y un topic nulo o vacío nunca está entre las candidatas).
                if n.id == c.id {
                    continue;
                }
                let Some(otra) = por_id.get(&n.id) else {
                    continue;
                };
                if otra.topic != c.topic {
                    continue;
                }
                // DA-2: `distance` de sqlite-vec es el f32 convertido a double; aquí el mismo f32.
                let sim = 1.0 - f64::from(n.distancia);
                if sim < o.umbral {
                    continue;
                }
                let clave = (c.id.min(otra.id), c.id.max(otra.id));
                if !vistos.insert(clave) {
                    continue;
                }
                let (vieja, nueva) = if c.created_at < otra.created_at
                    || (c.created_at == otra.created_at && c.id < otra.id)
                {
                    (c, *otra)
                } else {
                    (*otra, c)
                };
                pares.push(ParContradictorio {
                    topic: c.topic.clone(),
                    similitud: sim,
                    mas_vieja: ExtremoPar::de(vieja),
                    mas_nueva: ExtremoPar::de(nueva),
                });
            }
        }
    }
    let detectados = pares.len();
    // Estable, como `Array.prototype.sort`: a igual similitud, el orden de inserción.
    pares.sort_by(|a, b| {
        b.similitud
            .partial_cmp(&a.similitud)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    pares.truncate(o.max_pares);
    Ok(ResultadoContradicciones {
        pares,
        total_escaneadas: candidatas.len(),
        topics_con_varias: con_varias.len(),
        umbral: o.umbral,
        total_pares_detectados: detectados,
    })
}
