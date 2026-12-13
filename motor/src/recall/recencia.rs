//! Recencia del recall: ley de potencia con volatilidad y su ancla (porte de `Retrieval.js`,
//! líneas 268-277 y 533-543).
//!
//! `recencia = 1 / (1 + edad_en_días / 365 · volatilidad)`: cola larga estilo Ebbinghaus, donde la
//! volatilidad es la velocidad de olvido del Spark (una regla atemporal casi no envejece; el estado
//! de un mercado, mucho). La edad se mide desde el ANCLA, que depende del desacople:
//! - sin desacople (por defecto), la última EXPOSICIÓN (`last_recalled_at`, o la creación);
//! - con desacople, el último USO real (`last_useful_at`, que solo mueve `mark_useful`), de modo
//!   que salir en un recall no rejuvenece la traza (corta el «rico se hace más rico»).
//!
//! El «ahora» entra como parámetro: el reloj lo pone quien orquesta (una sola fuente de tiempo).
//! Las marcas son milisegundos desde la época, como en el almacén; este módulo es el ÚNICO que
//! las pasa a días.
//!
//! Puerta pública: [`AnclaDeRecencia`], [`ancla_ms`] y [`puntuacion_de_recencia`].

use crate::compat_js::numero_nulable_js;

/// `MS_PER_DAY` de Node (`1000 * 60 * 60 * 24`, exacto en `f64`).
const MS_POR_DIA: f64 = 86_400_000.0;
/// Días del año de la ley de potencia.
const DIAS_POR_ANO: f64 = 365.0;

/// De qué marca se mide la edad de un Spark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnclaDeRecencia {
    /// Última exposición (`last_recalled_at ?? created_at`): el comportamiento por defecto.
    Exposicion,
    /// Último uso real (`last_useful_at ?? created_at`): el desacople (`decouple_recency`).
    Uso,
}

impl AnclaDeRecencia {
    /// El ancla que corresponde al flag de desacople ya resuelto.
    pub fn desde_desacople(desacoplar: bool) -> Self {
        if desacoplar {
            AnclaDeRecencia::Uso
        } else {
            AnclaDeRecencia::Exposicion
        }
    }
}

/// Marca (ms) desde la que se mide la edad: la del ancla elegida o, si no existe, la creación
/// (el `??` de Node).
pub fn ancla_ms(
    ancla: AnclaDeRecencia,
    creada_ms: i64,
    ultimo_recall_ms: Option<i64>,
    ultimo_uso_ms: Option<i64>,
) -> i64 {
    match ancla {
        AnclaDeRecencia::Exposicion => ultimo_recall_ms,
        AnclaDeRecencia::Uso => ultimo_uso_ms,
    }
    .unwrap_or(creada_ms)
}

/// Puntuación de recencia en `(0, 1]` de un Spark anclado en `ancla_ms`, vista en `ahora_ms`.
///
/// Mismas operaciones y en el mismo orden que Node, para dar los mismos bits: la marca entera
/// pasa a `f64` (exacto por debajo de 2^53) ANTES de restar, y una volatilidad `NULL` vale `+0`
/// (aritmética de JavaScript: sin decaimiento), aunque el esquema la declara `NOT NULL`. Un
/// ancla en el futuro da edad negativa y recencia mayor que 1, como en Node.
pub fn puntuacion_de_recencia(ahora_ms: f64, ancla_ms: i64, volatilidad: Option<f64>) -> f64 {
    let edad_dias = (ahora_ms - ancla_ms as f64) / MS_POR_DIA;
    1.0 / (1.0 + (edad_dias / DIAS_POR_ANO) * numero_nulable_js(volatilidad))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn un_ano_con_volatilidad_uno_es_la_mitad() {
        let ahora = 365.0 * MS_POR_DIA;
        assert_eq!(puntuacion_de_recencia(ahora, 0, Some(1.0)), 0.5);
        assert_eq!(puntuacion_de_recencia(ahora, 0, None), 1.0);
    }

    #[test]
    fn el_ancla_cae_a_la_creacion() {
        assert_eq!(
            ancla_ms(AnclaDeRecencia::Exposicion, 5, Some(9), Some(7)),
            9
        );
        assert_eq!(ancla_ms(AnclaDeRecencia::Uso, 5, Some(9), Some(7)), 7);
        assert_eq!(ancla_ms(AnclaDeRecencia::Uso, 5, Some(9), None), 5);
        assert_eq!(AnclaDeRecencia::desde_desacople(true), AnclaDeRecencia::Uso);
    }
}
