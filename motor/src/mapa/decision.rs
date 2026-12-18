//! Qué hacer con las posiciones guardadas frente al grafo de ahora.
//!
//! Único dueño de la política de reutilizar, relajar en tibio o colocar en frío. Es una función
//! pura sobre lo leído, sin base de datos ni colocación: así se prueba cada rama sin montar un
//! corpus y la puerta del mapa solo ejecuta lo que aquí se decide.

use std::collections::HashMap;

use crate::almacen::grafo::{MotivoDescarte, Posicion, PosicionesGuardadas};
use crate::almacen::IdMemoria;
use crate::cifra::Huella;
use crate::mapa::colocacion::{PosicionPrevia, Punto};

/// Porcentaje de nodos sin posición guardada a partir del cual se coloca en frío aunque haya mapa
/// guardado: 40 pasos en tibio no recolocan una importación en masa (los nuevos entrarían todos
/// juntos en el centro de sus vecinos y apenas se separarían).
pub(super) const PORCENTAJE_NUEVOS_PARA_FRIO: usize = 20;

/// Lo que la puerta ha de hacer.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Decision {
    /// El mapa guardado vale tal cual: una posición por nodo, en el orden de los nodos. No se
    /// coloca ni se escribe.
    Reutilizar(Vec<Punto>),
    /// Colocar en tibio desde estas posiciones.
    Tibio(Vec<PosicionPrevia>),
    /// Colocar en frío. Lleva el motivo si había un valor guardado que no valía (la puerta lo
    /// cuenta); `None` si simplemente no había nada guardado o era un mapa demasiado distinto.
    Frio(Option<MotivoDescarte>),
}

/// Decide qué hacer con `guardado` para los nodos `ids` (por id ascendente) cuya huella es
/// `huella`.
pub(super) fn decidir(
    guardado: PosicionesGuardadas,
    huella: &Huella,
    ids: &[IdMemoria],
) -> Decision {
    let (huella_guardada, posiciones) = match guardado {
        PosicionesGuardadas::Ausente => return Decision::Frio(None),
        PosicionesGuardadas::Descartada(motivo) => return Decision::Frio(Some(motivo)),
        PosicionesGuardadas::Valida { huella, posiciones } => (huella, posiciones),
    };
    let por_id: HashMap<IdMemoria, Posicion> = posiciones.iter().map(|p| (p.id, *p)).collect();
    let previas: Vec<Option<Posicion>> = ids.iter().map(|id| por_id.get(id).copied()).collect();
    let sin_previa = previas.iter().filter(|p| p.is_none()).count();
    if sin_previa == 0 && huella_guardada == *huella {
        return Decision::Reutilizar(
            previas
                .iter()
                .flatten()
                .map(|p| Punto { x: p.x, y: p.y })
                .collect(),
        );
    }
    if sin_previa.saturating_mul(100) > ids.len().saturating_mul(PORCENTAJE_NUEVOS_PARA_FRIO) {
        return Decision::Frio(None);
    }
    Decision::Tibio(
        previas
            .iter()
            .flatten()
            .map(|p| PosicionPrevia {
                id: p.id,
                punto: Punto { x: p.x, y: p.y },
            })
            .collect(),
    )
}
