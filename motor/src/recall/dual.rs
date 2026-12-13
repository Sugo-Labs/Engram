//! Recuperación DUAL trigger + lesson del recall (porte de `Retrieval.js`, líneas 248-264,
//! 457-478 y 544-564): cómo se funden las dos similitudes en la «similitud para puntuar».
//!
//! - Z-sigmoide (por defecto): cada similitud se normaliza con la media y la desviación de SU
//!   espacio en el pool (`z`, contra el eclipse de un espacio por el otro), se mezclan con los
//!   pesos y una sigmoide devuelve el resultado a `[0, 1]`. Es monótona, así que el orden dual a
//!   solas no cambia; la escala `[0, 1]` es la que deja sumarla en la puntuación combinada.
//! - Convexa (brazo de control): `wt·sim_trigger + wl·sim_lesson` con los cosenos crudos.
//!
//! Un candidato sin vector de lesson (o fuera de los vecinos de lesson) tiene similitud de lesson
//! 0 ([`similitud_de_leccion`]), también en los estadísticos.
//!
//! Exponencial: la sigmoide usa [`exp_f64`], la propia y determinista entre sistemas (D-43), y no
//! `Math.exp` de V8 (fdlibm): adoptar otra función de JavaScript está descartado (D-82). Por eso la
//! z-sigmoide coincide con Node hasta unas pocas unidades del último bit, no al bit (D-88); el
//! resto del módulo, y la fusión convexa, sí son exactos.
//!
//! Puerta pública: [`Fusion`], [`AjustesDuales`], [`EstadisticosZ`], [`similitud_de_leccion`],
//! [`similitud_para_puntuar`], [`PESO_LECCION_PREDETERMINADO`] y
//! [`K_SIGMOIDE_PREDETERMINADA`].

use crate::inferencia::matematicas::exp_f64;

/// Peso de la lesson cuando la llamada no lo fija (el trigger pesa `1 - wl`).
pub const PESO_LECCION_PREDETERMINADO: f64 = 0.4;
/// Pendiente de la sigmoide (`DUAL_SIGMOID_K` de Node, que la lee de `ENGRAM_DUAL_SIGMOID_K`).
pub const K_SIGMOIDE_PREDETERMINADA: f64 = 1.0;
/// Por debajo de esta desviación el espacio no discrimina y se usa 1 (evita dividir por ~0).
const DESVIACION_MINIMA: f64 = 1e-9;

/// Cómo se funden las dos similitudes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fusion {
    /// Sigmoide de la mezcla de las puntuaciones z (por defecto).
    ZSigmoide,
    /// Mezcla convexa de los cosenos crudos.
    Convexa,
}

impl Fusion {
    /// La opción `dual.fusion`: solo `"convex"` elige la convexa; cualquier otra cosa (o nada), la
    /// z-sigmoide.
    pub fn desde_opcion(fusion: Option<&str>) -> Self {
        if fusion == Some("convex") {
            Fusion::Convexa
        } else {
            Fusion::ZSigmoide
        }
    }
}

/// Ajustes del modo dual ya resueltos.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AjustesDuales {
    /// Peso del espacio de trigger.
    pub peso_trigger: f64,
    /// Peso del espacio de lesson.
    pub peso_leccion: f64,
    /// Cómo se funden.
    pub fusion: Fusion,
    /// Pendiente de la sigmoide.
    pub k_sigmoide: f64,
}

impl AjustesDuales {
    /// Ajustes a partir de las opciones de la llamada (`lesson_weight` y `trigger_weight` solo si
    /// son números): la lesson pesa 0,4 por defecto y el trigger, lo que falte hasta 1.
    pub fn nuevos(
        peso_leccion: Option<f64>,
        peso_trigger: Option<f64>,
        fusion: Fusion,
        k_sigmoide: f64,
    ) -> Self {
        let peso_leccion = peso_leccion.unwrap_or(PESO_LECCION_PREDETERMINADO);
        AjustesDuales {
            peso_trigger: peso_trigger.unwrap_or(1.0 - peso_leccion),
            peso_leccion,
            fusion,
            k_sigmoide,
        }
    }
}

/// Media y desviación típica (poblacional) de las similitudes de un espacio en el pool.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EstadisticosZ {
    /// Media.
    pub media: f64,
    /// Desviación típica, o 1 si no supera `DESVIACION_MINIMA` (o es `NaN`).
    pub desviacion: f64,
}

impl EstadisticosZ {
    /// Los estadísticos de `valores` en su orden (el del pool: el orden de suma cambia los bits).
    /// Sin valores, media 0 y desviación 1.
    pub fn de(valores: &[f64]) -> Self {
        if valores.is_empty() {
            return EstadisticosZ {
                media: 0.0,
                desviacion: 1.0,
            };
        }
        let n = valores.len() as f64;
        let media = valores.iter().fold(0.0, |a, b| a + b) / n;
        // `(b - m) ** 2` de V8 es exactamente `(b - m) * (b - m)` (comprobado contra Node).
        let varianza = valores
            .iter()
            .fold(0.0, |a, b| a + (b - media) * (b - media))
            / n;
        let desviacion = varianza.sqrt();
        EstadisticosZ {
            media,
            // `sd > 1e-9 ? sd : 1`: un `NaN` tampoco pasa.
            desviacion: if desviacion > DESVIACION_MINIMA {
                desviacion
            } else {
                1.0
            },
        }
    }

    /// Puntuación z de `x` en este espacio.
    fn z(&self, x: f64) -> f64 {
        (x - self.media) / self.desviacion
    }
}

/// Similitud de lesson de un candidato: la de su vector o 0 si no tiene (el `?? 0` de Node).
pub fn similitud_de_leccion(similitud: Option<f64>) -> f64 {
    similitud.unwrap_or(0.0)
}

/// La similitud para puntuar de un candidato en modo dual.
///
/// `trigger` es la similitud del candidato (la del coseno o la blanqueada); los estadísticos los
/// calcula quien orquesta sobre todo el pool (los del trigger, sobre el coseno CRUDO del KNN).
pub fn similitud_para_puntuar(
    ajustes: &AjustesDuales,
    trigger: f64,
    leccion: f64,
    estadisticos_trigger: &EstadisticosZ,
    estadisticos_leccion: &EstadisticosZ,
) -> f64 {
    match ajustes.fusion {
        Fusion::Convexa => ajustes.peso_trigger * trigger + ajustes.peso_leccion * leccion,
        Fusion::ZSigmoide => {
            let z = ajustes.peso_trigger * estadisticos_trigger.z(trigger)
                + ajustes.peso_leccion * estadisticos_leccion.z(leccion);
            1.0 / (1.0 + exp_f64(-ajustes.k_sigmoide * z))
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn estadisticos_y_bordes() {
        let e = EstadisticosZ::de(&[1.0, 3.0]);
        assert_eq!((e.media, e.desviacion), (2.0, 1.0));
        let plano = EstadisticosZ::de(&[0.5, 0.5]);
        assert_eq!(plano.desviacion, 1.0);
        assert_eq!(EstadisticosZ::de(&[]).desviacion, 1.0);
    }

    #[test]
    fn pesos_por_defecto_y_fusiones() {
        let a = AjustesDuales::nuevos(None, None, Fusion::desde_opcion(Some("convex")), 1.0);
        assert_eq!((a.peso_trigger, a.peso_leccion), (1.0 - 0.4, 0.4));
        let e = EstadisticosZ::de(&[]);
        assert_eq!(
            similitud_para_puntuar(&a, 0.5, 0.25, &e, &e),
            0.6 * 0.5 + 0.4 * 0.25
        );
        let z = AjustesDuales::nuevos(None, None, Fusion::desde_opcion(None), 1.0);
        assert_eq!(similitud_para_puntuar(&z, 0.0, 0.0, &e, &e), 0.5);
    }
}
