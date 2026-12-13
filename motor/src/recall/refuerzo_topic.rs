//! Refuerzo por topic activo del recall (porte de `Retrieval.js`, líneas 220-246 y 583-590): suma
//! un `delta` a la puntuación de los candidatos cuyo topic está en la lista activa.
//!
//! Es ADITIVO y nunca filtra: no toca la similitud (el umbral sigue sobre proximidad pura) ni
//! descarta Sparks de otros topics. Qué topics están activos lo decide quien llama (el hook o el
//! agente); aquí llega la lista ya resuelta. La lista se NORMALIZA (`normalizeTopic`) porque los
//! topics del corpus ya son canónicos: un agente que pase «Arquitectura» refuerza «arquitectura».
//! Una lista que se queda vacía al normalizar NO es un refuerzo vacío sino ninguno: un refuerzo
//! vacío no subiría a nadie pero sí activaría el pool ampliado del reordenado.
//!
//! Puerta pública: [`RefuerzoTopic`] y [`DELTA_TOPIC_PREDETERMINADO`].

use crate::vocabulario::normalizar_topic;
use std::collections::HashSet;

/// `delta` cuando la llamada no trae uno numérico.
pub const DELTA_TOPIC_PREDETERMINADO: f64 = 0.04;

/// Refuerzo por topic de una llamada: el conjunto de topics canónicos y el `delta`.
#[derive(Debug, Clone, PartialEq)]
pub struct RefuerzoTopic {
    topics: HashSet<String>,
    delta: f64,
}

impl RefuerzoTopic {
    /// El refuerzo de la opción `topic_boost`: `topics` tal cual llegan y `delta` solo si es un
    /// número. `None` si no queda ningún topic tras normalizar.
    pub fn nuevo<'a, I: IntoIterator<Item = &'a str>>(
        topics: I,
        delta: Option<f64>,
    ) -> Option<Self> {
        let topics: HashSet<String> = topics
            .into_iter()
            .filter_map(|t| normalizar_topic(Some(t)))
            .filter(|t| !t.is_empty())
            .collect();
        if topics.is_empty() {
            return None;
        }
        Some(RefuerzoTopic {
            topics,
            delta: delta.unwrap_or(DELTA_TOPIC_PREDETERMINADO),
        })
    }

    /// El `delta` que se suma.
    pub fn delta(&self) -> f64 {
        self.delta
    }

    /// ¿Recibe el refuerzo un candidato con este topic? Un topic ausente o vacío, nunca.
    pub fn aplica_a(&self, topic: Option<&str>) -> bool {
        topic.is_some_and(|t| !t.is_empty() && self.topics.contains(t))
    }

    /// La puntuación tras el refuerzo y si se aplicó (`topic_boosted`).
    pub fn aplicar(&self, puntuacion: f64, topic: Option<&str>) -> (f64, bool) {
        if self.aplica_a(topic) {
            (puntuacion + self.delta, true)
        } else {
            (puntuacion, false)
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn normaliza_y_suma() {
        let r = RefuerzoTopic::nuevo(["  Arquitectura ", "-"], None).unwrap();
        assert_eq!(r.aplicar(0.5, Some("arquitectura")), (0.5 + 0.04, true));
        assert_eq!(r.aplicar(0.5, Some("Arquitectura")), (0.5, false));
        assert_eq!(r.aplicar(0.5, None), (0.5, false));
        assert!(RefuerzoTopic::nuevo(["  ", "--"], Some(1.0)).is_none());
    }
}
