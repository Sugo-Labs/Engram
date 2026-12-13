//! Fusión por rango (RRF) del canal coseno y el léxico (porte de `Retrieval.js`, líneas 279-288,
//! 480-502 y 571-582; la profundidad automática de `ScoringPipeline.js:124-128` usa la misma
//! fórmula y se la pide a este módulo).
//!
//! `rrf = 1/(K + rango_coseno) + 1/(K + rango_léxico)`, con cada término a 0 si el candidato no
//! está en ese canal. Al fundir por RANGO, la fusión es inmune a la compresión de escala del
//! coseno anisótropo y rescata relevantes de coseno bajo con un acierto léxico fuerte. Un rango es
//! la posición 1-based en el orden de su canal ([`rangos_por_posicion`]).
//!
//! `K` es un número de JavaScript a propósito: sale de `parseInt(ENGRAM_RRF_K)` y una basura da
//! `NaN` (puntuaciones `NaN`) como en Node; lo resuelve quien orquesta. No es la constante del
//! reranker (`reranker::ajustes::RRF_K_POR_DEFECTO`), que funde otro par de órdenes con otra
//! fórmula (rango 0-based) y no se configura.
//!
//! Puerta pública: [`K_RRF_PREDETERMINADA`], [`rangos_por_posicion`] y [`puntuacion_rrf`].

use std::collections::HashMap;
use std::hash::Hash;
use std::num::NonZeroUsize;

/// `K` por defecto (Cormack et al.).
pub const K_RRF_PREDETERMINADA: f64 = 60.0;

/// Rango 1-based de cada id en el orden de su canal (`new Map(filas.map((r, i) => [r.id, i + 1]))`):
/// si un id se repitiera, gana su ÚLTIMA posición, como en el `Map` de Node.
///
/// Genérico en la clave porque el pool de la profundidad automática se reconoce por el id crudo
/// de [`super::ConId`] y el recall por [`crate::almacen::id::IdMemoria`]: la regla es la misma.
pub fn rangos_por_posicion<K: Eq + Hash, I: IntoIterator<Item = K>>(
    ids: I,
) -> HashMap<K, NonZeroUsize> {
    ids.into_iter()
        .zip((1..).filter_map(NonZeroUsize::new))
        .collect()
}

/// Puntuación RRF de un candidato con sus rangos (o ninguno) en los dos canales.
///
/// El rango entero pasa a `f64` (exacto) y se suma a `K` antes de invertir, como en Node.
pub fn puntuacion_rrf(
    k: f64,
    rango_coseno: Option<NonZeroUsize>,
    rango_lexico: Option<NonZeroUsize>,
) -> f64 {
    let termino = |rango: Option<NonZeroUsize>| rango.map_or(0.0, |r| 1.0 / (k + r.get() as f64));
    termino(rango_coseno) + termino(rango_lexico)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::id::IdMemoria;

    fn id(n: i64) -> IdMemoria {
        IdMemoria::nuevo(n).unwrap()
    }

    #[test]
    fn rangos_y_puntuacion() {
        let r = rangos_por_posicion([id(7), id(3), id(7)]);
        assert_eq!(r.get(&id(7)).map(|x| x.get()), Some(3));
        assert_eq!(r.get(&id(3)).map(|x| x.get()), Some(2));
        let uno = NonZeroUsize::new(1);
        assert_eq!(puntuacion_rrf(60.0, uno, None), 1.0 / 61.0);
        assert_eq!(puntuacion_rrf(60.0, None, None), 0.0);
        assert!(puntuacion_rrf(f64::NAN, uno, None).is_nan());
    }
}
