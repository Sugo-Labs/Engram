//! Umbral ordinario del recall (porte de `stageThreshold`, `ScoringPipeline.js:56-63`, y del valor
//! por defecto de `Retrieval.js:167-170`).
//!
//! Se filtra ANTES de reordenar: reordenar por fecha o por puntuación el pool entero devolvería
//! recientes irrelevantes. En modo dual un candidato vale por su MEJOR espacio
//! ([`super::proximidad_de`], la misma proximidad que usa el piso adaptativo). El pool sin
//! filtrar se conserva aparte: la profundidad automática lo reordena para rescatar evidencia
//! profunda que el umbral excluiría.
//!
//! Puerta pública: [`UMBRAL_PREDETERMINADO`], [`supera_umbral`] y [`filtrar_por_umbral`].

use super::piso_adaptativo::{proximidad_de, ConProximidad};

/// Umbral sin opción, sin `MCP_MEMORY_DEFAULT_THRESHOLD` y sin umbrales orgánicos (escala e5; con
/// los orgánicos activos quien orquesta pasa el suyo).
pub const UMBRAL_PREDETERMINADO: f64 = 0.55;

/// ¿Pasa `candidato` el umbral? Con un umbral `NaN` no pasa nadie, como en Node.
pub fn supera_umbral<T: ConProximidad>(candidato: &T, umbral: f64) -> bool {
    proximidad_de(candidato) >= umbral
}

/// Los candidatos que pasan el umbral, en el orden en que llegan (el del KNN).
pub fn filtrar_por_umbral<T: ConProximidad + Clone>(pool: &[T], umbral: f64) -> Vec<T> {
    pool.iter()
        .filter(|c| supera_umbral(*c, umbral))
        .cloned()
        .collect()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::recall::ConId;

    #[derive(Clone, Debug, PartialEq)]
    struct C(i64, f64, Option<f64>);
    impl ConId for C {
        fn id(&self) -> i64 {
            self.0
        }
    }
    impl ConProximidad for C {
        fn similitud(&self) -> f64 {
            self.1
        }
        fn sim_leccion(&self) -> Option<f64> {
            self.2
        }
    }

    #[test]
    fn dual_entra_por_su_mejor_espacio() {
        let pool = vec![
            C(1, 0.6, None),
            C(2, 0.2, Some(0.7)),
            C(3, 0.5, Some(0.1)),
            C(4, 0.55, None),
        ];
        let ids: Vec<i64> = filtrar_por_umbral(&pool, UMBRAL_PREDETERMINADO)
            .iter()
            .map(|c| c.0)
            .collect();
        assert_eq!(ids, vec![1, 2, 4]);
        assert!(filtrar_por_umbral(&pool, f64::NAN).is_empty());
    }
}
