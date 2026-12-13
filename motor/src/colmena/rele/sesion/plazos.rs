//! Las fechas límite de una sesión (2.2 y 2.7), todas en el reloj MONOTÓNICO: un salto del reloj
//! de pared no alarga ni acorta una sesión.
//!
//! Tres límites, y vence el primero:
//! - la vida: `TTL_DE_PREGUNTA` desde que se abre (recortada en el iniciador por el plazo de la
//!   oferta, 5.3);
//! - la fase: `PLAZO_APRETON` (respondedor, del mensaje 1 al 3) y después `PLAZO_ACUSE`
//!   (respondedor, del último trozo al acuse);
//! - la caducidad del carnet del par (2.7): su `exp` es una fecha de PARED; se traduce a plazo
//!   monotónico UNA vez, al verificarlo, con el desfase entre los dos relojes en ese momento.
//!
//! Que el carnet venza durante el transporte no es lo mismo que vencer el plazo: el primero se
//! avisa como `carnet_caducado` y el segundo como `plazo`. Si coinciden, gana el carnet (es la
//! causa que el otro extremo puede arreglar renovando).

use super::Momento;
use crate::colmena::rele::ErrorRele;

pub(super) use crate::colmena::protocolo::milisegundos;

/// Los límites vigentes de una sesión, en milisegundos monotónicos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Plazos {
    vida: u64,
    fase: u64,
    carnet: u64,
}

impl Plazos {
    /// Solo con la vida; sin plazo de fase ni carnet verificado todavía.
    pub(super) fn nuevos(vida_ms: u64) -> Plazos {
        Plazos {
            vida: vida_ms,
            fase: u64::MAX,
            carnet: u64::MAX,
        }
    }

    /// El límite de la fase en curso (sustituye al anterior).
    pub(super) fn fijar_fase(&mut self, limite_ms: u64) {
        self.fase = limite_ms;
    }

    /// El límite del carnet del par recién verificado: `caduca_en_ms` (pared, ya con la
    /// tolerancia de reloj aplicada por `pares`) trasladado al reloj monotónico con el desfase de
    /// `momento`. Un carnet que ya habría vencido queda con límite `momento.monotono_ms` o antes, y
    /// vence en la siguiente comprobación.
    pub(super) fn fijar_carnet(&mut self, momento: Momento, caduca_en_ms: i64) {
        let resta = caduca_en_ms.saturating_sub(momento.pared_ms);
        self.carnet = momento.monotono_ms.saturating_add_signed(resta);
    }

    /// Qué límite ha vencido en `ahora_ms`, si alguno. Un límite vence al ALCANZARLO (`<=`).
    pub(super) fn vencido(&self, ahora_ms: u64) -> Option<ErrorRele> {
        let tiempo = self.vida.min(self.fase);
        if self.carnet <= ahora_ms && self.carnet <= tiempo {
            Some(ErrorRele::CarnetDelParVencido)
        } else if tiempo <= ahora_ms {
            Some(ErrorRele::Plazo)
        } else {
            None
        }
    }

    /// El primer límite que vencerá.
    pub(super) fn proximo(&self) -> u64 {
        self.vida.min(self.fase).min(self.carnet)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn vence_el_primero_y_al_alcanzarlo() {
        let mut p = Plazos::nuevos(60_000);
        assert_eq!(p.proximo(), 60_000);
        assert_eq!(p.vencido(59_999), None);
        assert_eq!(p.vencido(60_000), Some(ErrorRele::Plazo));
        p.fijar_fase(10_000);
        assert_eq!(p.proximo(), 10_000);
        assert_eq!(p.vencido(9_999), None);
        assert_eq!(p.vencido(10_000), Some(ErrorRele::Plazo));
    }

    #[test]
    fn el_carnet_se_traduce_con_el_desfase_y_gana_si_coincide() {
        let mut p = Plazos::nuevos(60_000);
        // Pared 1_780_000_000_000 ↔ monotónico 1_000; caduca 5 s de pared después.
        let m = Momento {
            monotono_ms: 1_000,
            pared_ms: 1_780_000_000_000,
        };
        p.fijar_carnet(m, 1_780_000_005_000);
        assert_eq!(p.proximo(), 6_000);
        assert_eq!(p.vencido(5_999), None);
        assert_eq!(p.vencido(6_000), Some(ErrorRele::CarnetDelParVencido));
        p.fijar_fase(6_000);
        assert_eq!(p.vencido(6_000), Some(ErrorRele::CarnetDelParVencido));
        p.fijar_fase(5_000);
        assert_eq!(p.vencido(6_000), Some(ErrorRele::Plazo));
        // Un carnet ya vencido según el reloj de pared vence en el acto, sin desbordar.
        let mut q = Plazos::nuevos(60_000);
        q.fijar_carnet(m, i64::MIN);
        assert_eq!(q.vencido(1_000), Some(ErrorRele::CarnetDelParVencido));
        q.fijar_carnet(m, i64::MAX);
        assert_eq!(q.proximo(), 60_000);
    }
}
