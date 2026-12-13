//! Puntuación combinada del recall (porte de `Retrieval.js`, líneas 189-218 y 565-570):
//! `α·recencia + β·importancia + γ·similitud + δ·utilidad`.
//!
//! Es la fórmula de Generative Agents (Stanford) con el término de interacción de MemoryOS. El
//! término δ lee la columna `interaction_richness` tal cual (utilidad demostrada por exposición,
//! que mantienen el alta, `mark_useful` y el refresco): cero modelo y cero cálculo aquí. Con
//! δ = 0 (por defecto) el término está apagado y la suma es idéntica a la de tres términos.
//!
//! La similitud del término γ es la «similitud para puntuar» (`sim_for_score`): la del coseno o,
//! en modo dual, la fusión de los dos espacios (ver [`super::dual`]); así dual y pesos se suman.
//!
//! La resolución de los pesos (opción de la llamada, luego `ENGRAM_{ALPHA,BETA,GAMMA,DELTA}`,
//! luego los valores por defecto) es de quien orquesta: aquí entran ya resueltos.
//!
//! Puerta pública: [`Pesos`], [`PESOS_PREDETERMINADOS`] y [`puntuacion_combinada`].

use crate::compat_js::numero_nulable_js;

/// Pesos de la puntuación combinada. Datos planos: cualquier número vale, como en Node (un peso
/// `NaN` de un entorno con basura da puntuaciones `NaN` y el reordenado lo trata como Node).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pesos {
    /// α, peso de la recencia.
    pub alfa: f64,
    /// β, peso de la importancia.
    pub beta: f64,
    /// γ, peso de la similitud.
    pub gamma: f64,
    /// δ, peso de la utilidad demostrada (`interaction_richness`).
    pub delta: f64,
}

/// Pesos por defecto: α 0,15, β 0,25, γ 0,60 y δ 0 (el término de utilidad, apagado hasta que el
/// experimento del canario demuestre que mejora el orden).
pub const PESOS_PREDETERMINADOS: Pesos = Pesos {
    alfa: 0.15,
    beta: 0.25,
    gamma: 0.60,
    delta: 0.0,
};

/// La puntuación combinada de un candidato.
///
/// Suma de izquierda a derecha, como el `+` de JavaScript (Rust no contrae a FMA): mismos bits que
/// Node. Una importancia o utilidad `NULL` vale `+0` (aritmética de JavaScript), aunque el esquema
/// las declara `NOT NULL`.
pub fn puntuacion_combinada(
    pesos: &Pesos,
    recencia: f64,
    importancia: Option<f64>,
    similitud_para_puntuar: f64,
    utilidad: Option<f64>,
) -> f64 {
    pesos.alfa * recencia
        + pesos.beta * numero_nulable_js(importancia)
        + pesos.gamma * similitud_para_puntuar
        + pesos.delta * numero_nulable_js(utilidad)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn con_delta_cero_es_la_de_tres_terminos() {
        let p = PESOS_PREDETERMINADOS;
        let s = puntuacion_combinada(&p, 0.5, Some(0.8), 0.7, Some(0.9));
        assert_eq!(s, 0.15 * 0.5 + 0.25 * 0.8 + 0.60 * 0.7 + 0.0 * 0.9);
        assert_eq!(
            puntuacion_combinada(&p, 0.5, None, 0.7, None),
            0.15 * 0.5 + 0.25 * 0.0 + 0.60 * 0.7 + 0.0
        );
    }
}
