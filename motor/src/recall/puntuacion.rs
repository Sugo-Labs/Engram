//! Puntuación del POOL del recall: compone recencia, similitud dual, puntuación combinada, RRF y
//! refuerzo de topic para cada candidato, en el orden de Node (porte del `rows.map` de
//! `Retrieval.js`, líneas 516-590).
//!
//! El orden de composición ES la regla: la puntuación base es la combinada (con pesos) o la
//! similitud para puntuar; si el RRF está activo, la SUSTITUYE; el refuerzo de topic se suma al
//! final, sea cual sea la base. Cada término lo calcula su dueño ([`super::recencia`],
//! [`super::dual`], [`super::combinada`], [`super::rrf`], [`super::refuerzo_topic`]).
//!
//! Funciones puras sobre un candidato genérico (patrón D-40): sin SQL, sin reloj y sin entorno.
//! Quien orquesta trae el pool del almacén EN ORDEN DE DISTANCIA (la posición es el rango coseno y
//! el orden de suma de los estadísticos z), las similitudes de lesson y los rangos léxicos, y los
//! ajustes ya resueltos.
//!
//! Puerta pública: [`FilaPuntuable`], [`AjustesPuntuacion`], [`CanalDual`], [`CanalRrf`],
//! [`Puntuacion`] y [`puntuar_pool`].

use super::combinada::{puntuacion_combinada, Pesos};
use super::dual::{similitud_de_leccion, similitud_para_puntuar, AjustesDuales, EstadisticosZ};
use super::recencia::{ancla_ms, puntuacion_de_recencia, AnclaDeRecencia};
use super::refuerzo_topic::RefuerzoTopic;
use super::rrf::{puntuacion_rrf, rangos_por_posicion};
use crate::almacen::id::IdMemoria;
use crate::almacen::recuperacion::Candidato;
use std::collections::HashMap;
use std::num::NonZeroUsize;

/// Lo que la puntuación necesita de una fila del pool. Un rasgo y no una estructura: la fila real
/// arrastra todas las columnas de la memoria y copiarla por etapa sería coste puro.
pub trait FilaPuntuable {
    /// Id de la memoria.
    fn id(&self) -> IdMemoria;
    /// `1 - distance` del KNN de trigger: la base de los estadísticos z del dual (sin blanqueo).
    fn similitud_knn(&self) -> f64;
    /// Similitud del candidato: el coseno del KNN o, con blanqueo, la recalculada.
    fn similitud(&self) -> f64;
    /// `created_at` (ms).
    fn creada_ms(&self) -> i64;
    /// `last_recalled_at` (ms).
    fn ultimo_recall_ms(&self) -> Option<i64>;
    /// `last_useful_at` (ms).
    fn ultimo_uso_ms(&self) -> Option<i64>;
    /// `volatility`.
    fn volatilidad(&self) -> Option<f64>;
    /// `importance`.
    fn importancia(&self) -> Option<f64>;
    /// `interaction_richness` (utilidad demostrada).
    fn utilidad(&self) -> Option<f64>;
    /// `topic`.
    fn topic(&self) -> Option<&str>;
}

/// El candidato del almacén, sin blanqueo: su similitud es la del KNN.
impl FilaPuntuable for Candidato {
    fn id(&self) -> IdMemoria {
        self.memoria.id
    }
    fn similitud_knn(&self) -> f64 {
        Candidato::similitud(self)
    }
    fn similitud(&self) -> f64 {
        Candidato::similitud(self)
    }
    fn creada_ms(&self) -> i64 {
        self.memoria.created_at
    }
    fn ultimo_recall_ms(&self) -> Option<i64> {
        self.memoria.last_recalled_at
    }
    fn ultimo_uso_ms(&self) -> Option<i64> {
        self.memoria.last_useful_at
    }
    fn volatilidad(&self) -> Option<f64> {
        self.memoria.volatility
    }
    fn importancia(&self) -> Option<f64> {
        self.memoria.importance
    }
    fn utilidad(&self) -> Option<f64> {
        self.memoria.interaction_richness
    }
    fn topic(&self) -> Option<&str> {
        self.memoria.topic.as_deref()
    }
}

/// Canal dual: los ajustes y la similitud de lesson de cada id que salió en los vecinos de lesson.
#[derive(Debug, Clone, Copy)]
pub struct CanalDual<'a> {
    /// Pesos, fusión y pendiente.
    pub ajustes: AjustesDuales,
    /// `1 - distance` de los vecinos de lesson, por id.
    pub similitudes_leccion: &'a HashMap<IdMemoria, f64>,
}

/// Canal RRF: la `K` y el rango léxico (BM25) de cada id que casó con el texto de la consulta.
#[derive(Debug, Clone, Copy)]
pub struct CanalRrf<'a> {
    /// Constante de la fusión.
    pub k: f64,
    /// Rango 1-based por relevancia léxica, por id.
    pub rangos_lexicos: &'a HashMap<IdMemoria, NonZeroUsize>,
}

/// Ajustes de puntuación de una llamada, ya resueltos. Cada `None` es una palanca apagada.
#[derive(Debug, Clone, Copy)]
pub struct AjustesPuntuacion<'a> {
    /// El «ahora» de la llamada (ms; `options.now` o el reloj de quien orquesta).
    pub ahora_ms: f64,
    /// Ancla de la recencia (desacople).
    pub ancla: AnclaDeRecencia,
    /// Puntuación combinada.
    pub pesos: Option<Pesos>,
    /// Recuperación dual.
    pub dual: Option<CanalDual<'a>>,
    /// Fusión RRF con el canal léxico.
    pub rrf: Option<CanalRrf<'a>>,
    /// Refuerzo por topic.
    pub refuerzo: Option<&'a RefuerzoTopic>,
}

/// Lo que la puntuación añade a un candidato (los campos de puntuación del Spark de Node).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Puntuacion {
    /// `recency_score`.
    pub recencia: f64,
    /// `sim_lesson`: solo en modo dual.
    pub sim_leccion: Option<f64>,
    /// `rrf_score`: solo con RRF.
    pub rrf: Option<f64>,
    /// `lex_rank`: solo con RRF y si el candidato casó por texto.
    pub rango_lexico: Option<NonZeroUsize>,
    /// `score`: la que rige el reordenado.
    pub puntuacion: f64,
    /// `topic_boosted`.
    pub reforzado: bool,
}

/// Puntúa cada candidato del pool, en su orden (`resultado[i]` es el de `pool[i]`).
///
/// `pool` va en el orden del KNN de trigger: su posición es el rango coseno del RRF y los
/// estadísticos z del dual se suman en ese orden (cambiarlo cambia los bits).
pub fn puntuar_pool<T: FilaPuntuable>(
    pool: &[T],
    ajustes: &AjustesPuntuacion<'_>,
) -> Vec<Puntuacion> {
    let leccion_de = |canal: &CanalDual<'_>, fila: &T| {
        similitud_de_leccion(canal.similitudes_leccion.get(&fila.id()).copied())
    };
    let estadisticos = ajustes.dual.map(|canal| {
        let trigger: Vec<f64> = pool.iter().map(FilaPuntuable::similitud_knn).collect();
        let leccion: Vec<f64> = pool.iter().map(|f| leccion_de(&canal, f)).collect();
        (EstadisticosZ::de(&trigger), EstadisticosZ::de(&leccion))
    });
    let rangos_coseno = ajustes
        .rrf
        .map(|_| rangos_por_posicion(pool.iter().map(FilaPuntuable::id)));

    pool.iter()
        .map(|fila| {
            let ancla = ancla_ms(
                ajustes.ancla,
                fila.creada_ms(),
                fila.ultimo_recall_ms(),
                fila.ultimo_uso_ms(),
            );
            let recencia = puntuacion_de_recencia(ajustes.ahora_ms, ancla, fila.volatilidad());
            let similitud = fila.similitud();
            let (sim_leccion, sim_para_puntuar) = match (ajustes.dual, estadisticos) {
                (Some(canal), Some((est_t, est_l))) => {
                    let leccion = leccion_de(&canal, fila);
                    let s =
                        similitud_para_puntuar(&canal.ajustes, similitud, leccion, &est_t, &est_l);
                    (Some(leccion), s)
                }
                _ => (None, similitud),
            };
            let mut puntuacion = match &ajustes.pesos {
                Some(p) => puntuacion_combinada(
                    p,
                    recencia,
                    fila.importancia(),
                    sim_para_puntuar,
                    fila.utilidad(),
                ),
                None => sim_para_puntuar,
            };
            let (mut rrf, mut rango_lexico) = (None, None);
            if let (Some(canal), Some(rangos)) = (ajustes.rrf, rangos_coseno.as_ref()) {
                let lexico = canal.rangos_lexicos.get(&fila.id()).copied();
                let fusion = puntuacion_rrf(canal.k, rangos.get(&fila.id()).copied(), lexico);
                (rrf, rango_lexico, puntuacion) = (Some(fusion), lexico, fusion);
            }
            let reforzado = match ajustes.refuerzo {
                Some(r) => {
                    let (p, aplicado) = r.aplicar(puntuacion, fila.topic());
                    puntuacion = p;
                    aplicado
                }
                None => false,
            };
            Puntuacion {
                recencia,
                sim_leccion,
                rrf,
                rango_lexico,
                puntuacion,
                reforzado,
            }
        })
        .collect()
}
