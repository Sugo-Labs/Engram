//! Autorregulación de la profundidad automática: el LAZO que mueve el dial `alfa` por
//! utilidad por token (porte de `src/auto-depth-tuner.js`).
//!
//! Por qué (decisión de 27/06/2026): el control justo demostró que la mejora de la profundidad
//! automática en el banco dorado era VOLUMEN (bajar el umbral), no el reordenado, y que `recall@k`
//! premia volumen, así que no sirve de juez. El eje correcto es UTILIDAD por TOKEN: la
//! profundidad vale si devuelve POCOS Y BUENOS. Pero el `alfa` óptimo no se conoce a priori y
//! depende del corpus: el motor lo APRENDE del uso real, sin LLM, igual que la fuerza de
//! asociación emerge del uso.
//!
//! El lazo: SENSOR = el canario (tasa de utilidad de los «pata negra» y cuántos se devolvieron);
//! CONTROL = este módulo, PURO; ACTUADOR = persistir el dial en el corpus (lo hace quien llama).
//! El camino caliente solo lee el dial; el lazo corre FUERA de línea.
//!
//! Regla (`alfa` = corte RRF relativo al líder; menos `alfa` = más profundidad): con muestra
//! insuficiente NO se mueve (no oscilar con ruido); tasa alta (sirven) baja `alfa`; tasa baja
//! (son morralla) lo sube y tiende a APAGADO efectivo; en medio, zona muerta (histéresis contra
//! el ping-pong). Paso pequeño y zona muerta convergen sin oscilar. Subir `alfa` no es daño: el
//! recall@k baja pero los tokens también; el lazo optimiza la RAZÓN, no el recall.
//!
//! Puerta pública: [`ParametrosRegulador`], [`decidir_alfa`], [`ResultadoRegulador`],
//! [`MotivoRegulador`].

use crate::compat_js::redondear_js;

/// Parámetros del controlador.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParametrosRegulador {
    /// «Pata negra» evaluados mínimos para mover el dial (gated por muestra).
    pub muestra_minima: f64,
    /// Paso por ajuste (pequeño, para no oscilar).
    pub paso: f64,
    /// Máxima profundidad (entra casi todo lo doble confirmado).
    pub alfa_min: f64,
    /// Profundidad mínima (solo el líder, APAGADO efectivo).
    pub alfa_max: f64,
    /// Tasa de utilidad por debajo (o igual) de la cual es morralla: endurecer.
    pub objetivo_bajo: f64,
    /// Tasa de utilidad por encima (o igual) de la cual sirven: relajar.
    pub objetivo_alto: f64,
}

impl Default for ParametrosRegulador {
    fn default() -> Self {
        ParametrosRegulador {
            muestra_minima: 20.0,
            paso: 0.1,
            alfa_min: 0.10,
            alfa_max: 1.0,
            objetivo_bajo: 0.15,
            objetivo_alto: 0.45,
        }
    }
}

/// Por qué el lazo movió (o no) el dial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotivoRegulador {
    /// Muestra insuficiente: no se mueve.
    MuestraInsuficiente,
    /// Tasa alta: se relaja el corte (más profundidad).
    RelajarPorUtilidad,
    /// Tasa baja: se endurece el corte (menos profundidad).
    EndurecerPorRuido,
    /// Zona muerta: no se mueve.
    Estable,
    /// Pedía relajar pero ya está en el suelo.
    EnElSuelo,
    /// Pedía endurecer pero ya está en el techo.
    EnElTecho,
}

impl MotivoRegulador {
    /// Identificador estable del motivo (el que muestran la consola y su JSON; es el contrato
    /// textual del lazo, y su único dueño).
    pub const fn nombre(self) -> &'static str {
        match self {
            MotivoRegulador::MuestraInsuficiente => "insufficient-sample",
            MotivoRegulador::RelajarPorUtilidad => "useful-relax",
            MotivoRegulador::EndurecerPorRuido => "noise-tighten",
            MotivoRegulador::Estable => "stable",
            MotivoRegulador::EnElSuelo => "at-floor",
            MotivoRegulador::EnElTecho => "at-ceiling",
        }
    }
}

/// Decisión del lazo.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResultadoRegulador {
    /// Nuevo `alfa`, redondeado a 3 decimales y acotado.
    pub alfa: f64,
    /// ¿Cambió respecto al actual (ya acotado)?
    pub movido: bool,
    /// Motivo.
    pub motivo: MotivoRegulador,
}

/// Decide el siguiente `alfa` del lazo (pura).
///
/// - `alfa`: dial actual.
/// - `n_eval`: «pata negra» DISTINTOS evaluados en la ventana (denominador de la tasa).
/// - `tasa_util`: fracción de esos marcados útiles.
pub fn decidir_alfa(
    alfa: f64,
    n_eval: f64,
    tasa_util: f64,
    p: &ParametrosRegulador,
) -> ResultadoRegulador {
    let redondear = |a: f64| redondear_js(a * 1000.0) / 1000.0;
    // `Math.min(max, Math.max(min, a))`: con `NaN` JavaScript devuelve `NaN` (`f64::min` lo
    // ignoraría y devolvería el otro operando).
    let acotar = |a: f64| {
        if a.is_nan() {
            f64::NAN
        } else {
            redondear(p.alfa_max.min(p.alfa_min.max(a)))
        }
    };
    let actual = acotar(alfa);
    if !n_eval.is_finite() || n_eval < p.muestra_minima {
        return ResultadoRegulador {
            alfa: actual,
            movido: false,
            motivo: MotivoRegulador::MuestraInsuficiente,
        };
    }
    let (mut siguiente, mut motivo) = (actual, MotivoRegulador::Estable);
    if tasa_util >= p.objetivo_alto {
        siguiente = acotar(actual - p.paso);
        motivo = if siguiente < actual {
            MotivoRegulador::RelajarPorUtilidad
        } else {
            MotivoRegulador::EnElSuelo
        };
    } else if tasa_util <= p.objetivo_bajo {
        siguiente = acotar(actual + p.paso);
        motivo = if siguiente > actual {
            MotivoRegulador::EndurecerPorRuido
        } else {
            MotivoRegulador::EnElTecho
        };
    }
    ResultadoRegulador {
        alfa: siguiente,
        // `next !== cur` de JavaScript: `NaN` es distinto de sí mismo.
        movido: siguiente != actual,
        motivo,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn mueve_con_muestra_suficiente_y_respeta_la_zona_muerta() {
        let p = ParametrosRegulador::default();
        let r = decidir_alfa(0.85, 30.0, 0.6, &p);
        assert_eq!(
            (r.alfa, r.movido, r.motivo),
            (0.75, true, MotivoRegulador::RelajarPorUtilidad)
        );
        let r = decidir_alfa(0.85, 30.0, 0.1, &p);
        assert_eq!(
            (r.alfa, r.motivo),
            (0.95, MotivoRegulador::EndurecerPorRuido)
        );
        assert_eq!(
            decidir_alfa(0.85, 30.0, 0.3, &p).motivo,
            MotivoRegulador::Estable
        );
        assert_eq!(
            decidir_alfa(0.85, 5.0, 0.9, &p).motivo,
            MotivoRegulador::MuestraInsuficiente
        );
        assert_eq!(
            decidir_alfa(1.0, 30.0, 0.0, &p).motivo,
            MotivoRegulador::EnElTecho
        );
        assert_eq!(
            decidir_alfa(0.1, 30.0, 1.0, &p).motivo,
            MotivoRegulador::EnElSuelo
        );
    }
}
