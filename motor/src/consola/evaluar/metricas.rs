//! Métricas de calidad del recall con relevancia binaria (porte de las funciones puras de
//! `bin/eval.js`): precisión, recall, rango recíproco, nDCG, media, mediana, intervalo de confianza
//! por bootstrap y el redondeo a milésimas con el que se imprimen todas.
//!
//! Es el ÚNICO dueño de estas fórmulas: el informe, la línea base y el barrido del piso adaptativo
//! las piden aquí y nadie las recalcula (si una cambia, cambia para todos a la vez).
//!
//! Puerta pública: [`precision_en_k`], [`recall_en_k`], [`rango_reciproco`], [`ndcg_en_k`],
//! [`media`], [`mediana`], [`intervalo_bootstrap`] y [`r3`].

use crate::compat_js::redondear_js;
use std::collections::HashSet;

/// `Math.round(x * 1000) / 1000`: la precisión con la que se imprime y se congela todo.
pub fn r3(x: f64) -> f64 {
    redondear_js(x * 1000.0) / 1000.0
}

/// Aciertos de los `k` primeros: cuántos de `ordenados[..k]` son relevantes.
fn aciertos(ordenados: &[i64], relevantes: &HashSet<i64>, k: usize) -> usize {
    ordenados
        .iter()
        .take(k)
        .filter(|id| relevantes.contains(id))
        .count()
}

/// Precisión@k: aciertos de los `k` primeros entre `k` (0 si `k` es 0).
pub fn precision_en_k(ordenados: &[i64], relevantes: &HashSet<i64>, k: usize) -> f64 {
    if k == 0 {
        return 0.0;
    }
    aciertos(ordenados, relevantes, k) as f64 / k as f64
}

/// Recall@k: aciertos de los `k` primeros entre los relevantes. `None` sin relevantes (una
/// consulta negativa no tiene recall).
pub fn recall_en_k(ordenados: &[i64], relevantes: &HashSet<i64>, k: usize) -> Option<f64> {
    if relevantes.is_empty() {
        return None;
    }
    Some(aciertos(ordenados, relevantes, k) as f64 / relevantes.len() as f64)
}

/// Rango recíproco del primer relevante (`1 / posición`, la posición contada desde 1); 0 si
/// ninguno aparece en la ventana.
pub fn rango_reciproco(ordenados: &[i64], relevantes: &HashSet<i64>) -> f64 {
    ordenados
        .iter()
        .position(|id| relevantes.contains(id))
        .map_or(0.0, |i| 1.0 / (i as f64 + 1.0))
}

/// nDCG@k con ganancia binaria. `None` sin relevantes.
pub fn ndcg_en_k(ordenados: &[i64], relevantes: &HashSet<i64>, k: usize) -> Option<f64> {
    if relevantes.is_empty() {
        return None;
    }
    let descuento = |i: usize| 1.0 / (i as f64 + 2.0).log2();
    let dcg: f64 = ordenados
        .iter()
        .take(k)
        .enumerate()
        .filter(|(_, id)| relevantes.contains(id))
        .map(|(i, _)| descuento(i))
        .sum();
    let ideal: f64 = (0..k.min(relevantes.len())).map(descuento).sum();
    Some(if ideal == 0.0 { 0.0 } else { dcg / ideal })
}

/// Valores válidos: ni ausentes ni `NaN`.
fn validos(valores: impl IntoIterator<Item = Option<f64>>) -> Vec<f64> {
    valores
        .into_iter()
        .flatten()
        .filter(|x| !x.is_nan())
        .collect()
}

/// Media de los valores válidos; 0 si no queda ninguno (los agregados de un banco sin positivos
/// salen a 0, no a `NaN`).
pub fn media(valores: impl IntoIterator<Item = Option<f64>>) -> f64 {
    let xs = validos(valores);
    if xs.is_empty() {
        0.0
    } else {
        xs.iter().sum::<f64>() / xs.len() as f64
    }
}

/// Mediana (redondeada a milésimas) de los valores válidos; `None` si no queda ninguno. Robusta a
/// atípicos, por eso es la que resume la separabilidad.
pub fn mediana(valores: impl IntoIterator<Item = Option<f64>>) -> Option<f64> {
    let mut xs = validos(valores);
    if xs.is_empty() {
        return None;
    }
    xs.sort_by(f64::total_cmp);
    let medio = xs.len() / 2;
    Some(r3(if xs.len() % 2 == 1 {
        xs[medio]
    } else {
        (xs[medio - 1] + xs[medio]) / 2.0
    }))
}

/// Generador SplitMix64 de semilla fija: el bootstrap es reproducible entre ejecuciones (en Node
/// usaba `Math.random`, cuyo ruido hacía que dos corridas del mismo banco dieran intervalos
/// distintos; con n pequeño ese ruido se confundía con señal al comparar variantes).
struct Azar(u64);

impl Azar {
    fn siguiente(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Índice uniforme en `[0, n)`; `n` > 0.
    fn indice(&mut self, n: usize) -> usize {
        // Módulo sobre 64 bits: el sesgo con n de decenas es ~1e-18, irrelevante aquí.
        (self.siguiente() % n as u64) as usize
    }
}

/// Semilla fija del bootstrap.
const SEMILLA: u64 = 0x5EED_E0A1_B007_5712;

/// Intervalo de confianza al 95 % de la media por bootstrap (`b` remuestreos con reemplazo), con
/// los extremos redondeados a milésimas. `None` con menos de dos valores válidos.
pub fn intervalo_bootstrap(
    valores: impl IntoIterator<Item = Option<f64>>,
    b: usize,
) -> Option<(f64, f64)> {
    let xs = validos(valores);
    if xs.len() < 2 || b == 0 {
        return None;
    }
    let mut azar = Azar(SEMILLA);
    let mut medias: Vec<f64> = (0..b)
        .map(|_| {
            let suma: f64 = (0..xs.len()).map(|_| xs[azar.indice(xs.len())]).sum();
            suma / xs.len() as f64
        })
        .collect();
    medias.sort_by(f64::total_cmp);
    // Percentiles 2,5 y 97,5 como en Node: `floor(0.025 * B)` y `floor(0.975 * B)`.
    let inferior = medias[((0.025 * b as f64).floor() as usize).min(b - 1)];
    let superior = medias[((0.975 * b as f64).floor() as usize).min(b - 1)];
    Some((r3(inferior), r3(superior)))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn rel(ids: &[i64]) -> HashSet<i64> {
        ids.iter().copied().collect()
    }

    #[test]
    fn precision_y_recall_cuentan_los_k_primeros() {
        let r = rel(&[2, 9]);
        assert_eq!(precision_en_k(&[1, 2, 3], &r, 3), 1.0 / 3.0);
        assert_eq!(precision_en_k(&[1, 2, 3], &r, 0), 0.0);
        assert_eq!(recall_en_k(&[1, 2, 3], &r, 3), Some(0.5));
        assert_eq!(recall_en_k(&[1, 2, 3], &rel(&[]), 3), None);
    }

    #[test]
    fn rango_reciproco_es_uno_sobre_la_posicion() {
        assert_eq!(rango_reciproco(&[5, 6, 7], &rel(&[7])), 1.0 / 3.0);
        assert_eq!(rango_reciproco(&[5, 6, 7], &rel(&[1])), 0.0);
    }

    #[test]
    fn ndcg_perfecto_es_uno_y_sin_relevantes_no_aplica() {
        assert_eq!(ndcg_en_k(&[1, 2], &rel(&[1, 2]), 5), Some(1.0));
        assert_eq!(ndcg_en_k(&[1, 2], &rel(&[]), 5), None);
        let n = ndcg_en_k(&[9, 1], &rel(&[1]), 5).unwrap_or(0.0);
        assert!((n - 1.0 / 3.0_f64.log2()).abs() < 1e-12);
    }

    #[test]
    fn media_y_mediana_ignoran_ausentes_y_nan() {
        assert_eq!(media([Some(1.0), None, Some(f64::NAN), Some(3.0)]), 2.0);
        assert_eq!(media([None]), 0.0);
        assert_eq!(mediana([Some(3.0), Some(1.0), Some(2.0)]), Some(2.0));
        assert_eq!(mediana([Some(1.0), Some(2.0)]), Some(1.5));
        assert_eq!(mediana([None]), None);
    }

    #[test]
    fn el_bootstrap_es_reproducible_y_acotado() {
        let v = [Some(0.0), Some(1.0), Some(1.0), Some(0.0), Some(1.0)];
        let a = intervalo_bootstrap(v, 200);
        assert_eq!(a, intervalo_bootstrap(v, 200));
        let (lo, hi) = a.unwrap_or((9.0, 9.0));
        assert!(0.0 <= lo && lo <= hi && hi <= 1.0);
        assert_eq!(intervalo_bootstrap([Some(1.0)], 200), None);
    }
}
