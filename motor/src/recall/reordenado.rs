//! Reordenado final del recall (porte de `stageReorder`, `ScoringPipeline.js:71-95`, y de la
//! validación de `order_by` y el «¿hay reordenado?» de `Retrieval.js:182-187` y 413).
//!
//! Tres criterios, por prioridad:
//! - BANDAS: la similitud manda en bandas de ancho fijo (0,03 por defecto); dentro de una banda
//!   desempata la puntuación (RRF o combinada) y, a igualdad, la similitud cruda. Así la fusión
//!   léxica solo rescata casi-empates sin hundir aciertos semánticos de bajo solape.
//! - PUNTUACIÓN: con cualquier palanca de reordenado, por puntuación descendente.
//! - `order_by`: por fecha de creación o de actualización; con `similarity` no se toca (el orden
//!   del KNN ya es el final).
//!
//! La ordenación es la de V8 ([`ordenar_js`]): estable y con la semántica de `NaN` de
//! `Array.prototype.sort`, de modo que empates y puntuaciones `NaN` dan el mismo orden que Node.
//!
//! Puerta pública: [`OrdenDeSalida`], [`Palancas`], [`Reordenado`], [`Reordenable`], [`reordenar`]
//! y [`ANCHO_DE_BANDA_PREDETERMINADO`].

use crate::compat_js::ordenar_js;
use crate::error::ErrorOpcionRecall;

/// Ancho de banda por defecto (`ENGRAM_BAND`).
pub const ANCHO_DE_BANDA_PREDETERMINADO: f64 = 0.03;

/// Orden de salida pedido por la llamada (`order_by`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrdenDeSalida {
    /// `similarity` (por defecto): el del ranking.
    Similitud,
    /// `created_at_desc`.
    CreadaDescendente,
    /// `created_at_asc`.
    CreadaAscendente,
    /// `updated_at_desc`.
    ActualizadaDescendente,
}

/// Los valores admitidos, en el orden en que los enumera el mensaje de error de Node.
const ORDENES: [(&str, OrdenDeSalida); 4] = [
    ("similarity", OrdenDeSalida::Similitud),
    ("created_at_desc", OrdenDeSalida::CreadaDescendente),
    ("created_at_asc", OrdenDeSalida::CreadaAscendente),
    ("updated_at_desc", OrdenDeSalida::ActualizadaDescendente),
];

impl OrdenDeSalida {
    /// Valida la opción `order_by` (`None` es `similarity`).
    ///
    /// # Errors
    /// [`ErrorOpcionRecall::Desconocida`] con el mensaje de Node si el valor no es uno de los
    /// cuatro admitidos.
    pub fn desde_opcion(orden: Option<&str>) -> Result<Self, ErrorOpcionRecall> {
        let Some(texto) = orden else {
            return Ok(OrdenDeSalida::Similitud);
        };
        ORDENES
            .iter()
            .find(|(nombre, _)| *nombre == texto)
            .map(|(_, o)| *o)
            .ok_or_else(|| {
                let valores: Vec<&str> = ORDENES.iter().map(|(n, _)| *n).collect();
                ErrorOpcionRecall::Desconocida(format!(
                    "recall: order_by inválido \"{texto}\". Valores: {}",
                    valores.join(", ")
                ))
            })
    }
}

/// Palancas ya resueltas de una llamada que cambian el orden más allá de la similitud.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Palancas {
    /// Puntuación combinada.
    pub pesos: bool,
    /// Refuerzo por topic (con algún topic tras normalizar).
    pub refuerzo_topic: bool,
    /// Recuperación dual.
    pub dual: bool,
    /// Fusión RRF.
    pub rrf: bool,
    /// Bandas.
    pub bandas: bool,
    /// Blanqueo de la similitud.
    pub blanqueo: bool,
}

impl Palancas {
    /// `needsRerank`: ¿depende el orden final de algo más que la similitud? Gobierna el
    /// reordenado por puntuación y el tamaño del pool de candidatos.
    pub fn reordenan(&self) -> bool {
        self.pesos || self.refuerzo_topic || self.dual || self.rrf || self.bandas || self.blanqueo
    }
}

/// Criterio del reordenado final de una llamada.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reordenado {
    /// Bandas de similitud del ancho dado (`ENGRAM_BAND`, un número de JavaScript: sin validar,
    /// como en Node).
    Bandas(f64),
    /// Por puntuación descendente.
    PorPuntuacion,
    /// Por el `order_by` de la llamada.
    PorOrden(OrdenDeSalida),
}

impl Reordenado {
    /// El criterio que aplica Node: bandas si están activas; si no, puntuación si hay palancas de
    /// reordenado; si no, el `order_by`.
    pub fn elegir(bandas: bool, ancho: f64, palancas: &Palancas, orden: OrdenDeSalida) -> Self {
        if bandas {
            Reordenado::Bandas(ancho)
        } else if palancas.reordenan() {
            Reordenado::PorPuntuacion
        } else {
            Reordenado::PorOrden(orden)
        }
    }
}

/// Lo que el reordenado lee de un candidato.
pub trait Reordenable {
    /// `similarity`.
    fn similitud(&self) -> f64;
    /// `score`.
    fn puntuacion(&self) -> f64;
    /// `created_at` (ms).
    fn creada_ms(&self) -> i64;
    /// `updated_at` (ms).
    fn actualizada_ms(&self) -> i64;
}

/// Igual que [`ConProximidad`](super::piso_adaptativo::ConProximidad): reordenar `Vec<&T>` no copia filas.
impl<T: Reordenable + ?Sized> Reordenable for &T {
    fn similitud(&self) -> f64 {
        (**self).similitud()
    }
    fn puntuacion(&self) -> f64 {
        (**self).puntuacion()
    }
    fn creada_ms(&self) -> i64 {
        (**self).creada_ms()
    }
    fn actualizada_ms(&self) -> i64 {
        (**self).actualizada_ms()
    }
}

/// Reordena en su sitio los candidatos que pasaron el umbral.
///
/// Los comparadores son los de Node escritos con la misma aritmética (`f64`: las fechas pasan a
/// número antes de restar), así que cada comparación devuelve el mismo número y la ordenación de
/// V8 hace el resto.
pub fn reordenar<T: Reordenable>(candidatos: &mut Vec<T>, criterio: &Reordenado) {
    match *criterio {
        Reordenado::Bandas(ancho) => ordenar_js(candidatos, |a, b| {
            let (ba, bb) = (
                (a.similitud() / ancho).floor(),
                (b.similitud() / ancho).floor(),
            );
            if ba != bb {
                bb - ba
            } else if b.puntuacion() != a.puntuacion() {
                b.puntuacion() - a.puntuacion()
            } else {
                b.similitud() - a.similitud()
            }
        }),
        Reordenado::PorPuntuacion => {
            ordenar_js(candidatos, |a, b| b.puntuacion() - a.puntuacion());
        }
        Reordenado::PorOrden(OrdenDeSalida::CreadaDescendente) => {
            ordenar_js(candidatos, |a, b| {
                b.creada_ms() as f64 - a.creada_ms() as f64
            });
        }
        Reordenado::PorOrden(OrdenDeSalida::CreadaAscendente) => {
            ordenar_js(candidatos, |a, b| {
                a.creada_ms() as f64 - b.creada_ms() as f64
            });
        }
        Reordenado::PorOrden(OrdenDeSalida::ActualizadaDescendente) => {
            ordenar_js(candidatos, |a, b| {
                b.actualizada_ms() as f64 - a.actualizada_ms() as f64
            })
        }
        Reordenado::PorOrden(OrdenDeSalida::Similitud) => {}
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn order_by_invalido_con_el_mensaje_de_node() {
        let e = OrdenDeSalida::desde_opcion(Some("fecha")).unwrap_err();
        assert_eq!(
            e.to_string(),
            "recall: order_by inválido \"fecha\". Valores: similarity, created_at_desc, created_at_asc, updated_at_desc"
        );
        assert_eq!(
            OrdenDeSalida::desde_opcion(None),
            Ok(OrdenDeSalida::Similitud)
        );
    }

    #[test]
    fn prioridad_del_criterio() {
        let p = Palancas {
            rrf: true,
            ..Palancas::default()
        };
        assert_eq!(
            Reordenado::elegir(true, 0.03, &p, OrdenDeSalida::Similitud),
            Reordenado::Bandas(0.03)
        );
        assert_eq!(
            Reordenado::elegir(false, 0.03, &p, OrdenDeSalida::CreadaAscendente),
            Reordenado::PorPuntuacion
        );
        assert_eq!(
            Reordenado::elegir(
                false,
                0.03,
                &Palancas::default(),
                OrdenDeSalida::CreadaAscendente
            ),
            Reordenado::PorOrden(OrdenDeSalida::CreadaAscendente)
        );
    }
}
