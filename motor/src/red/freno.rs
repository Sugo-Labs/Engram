//! Freno de un bucle aceptador ante fallos repetidos (de `accept` o de pánicos de su iteración).
//!
//! Sin freno, un fallo permanente (sin descriptores libres, un pánico que se repite con cada
//! conexión) haría girar el hilo en vacío al 100 % de un núcleo y llenaría el registro. La espera
//! sube de 50 ms a 1 s con retroceso exponencial y la regla vive aquí una sola vez: los dos
//! aceptadores (tubería local y HTTP) se la piden, no la recalculan.
//!
//! Puerta (del módulo `red`): [`Freno`].

use std::time::Duration;

/// Primera espera de una racha de fallos.
const BASE_MS: u64 = 50;
/// Tope de la espera.
const TOPE_MS: u64 = 1_000;
/// Más allá de este exponente la espera ya está en el tope.
const EXPONENTE_MAXIMO: u32 = 5;

/// Cuenta la racha de fallos seguidos y dice cuánto esperar tras el último.
#[derive(Debug, Default)]
pub(crate) struct Freno {
    racha: u32,
}

impl Freno {
    /// Sin racha.
    pub(crate) fn nuevo() -> Self {
        Self::default()
    }

    /// Una iteración salió bien: la racha se acaba.
    pub(crate) fn reiniciar(&mut self) {
        self.racha = 0;
    }

    /// ¿Es el primer fallo de la racha? Solo ese se anota en el registro, para no llenarlo.
    pub(crate) fn es_primero(&self) -> bool {
        self.racha == 0
    }

    /// Anota un fallo y devuelve lo que hay que esperar antes de reintentar. Saturado: una racha
    /// eterna no desborda el contador.
    pub(crate) fn fallar(&mut self) -> Duration {
        self.racha = self.racha.saturating_add(1);
        let ms = BASE_MS
            .saturating_mul(1u64 << self.racha.min(EXPONENTE_MAXIMO))
            .min(TOPE_MS);
        Duration::from_millis(ms)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn sube_y_se_queda_en_el_tope() {
        let mut f = Freno::nuevo();
        assert!(f.es_primero());
        let esperas: Vec<u128> = (0..8).map(|_| f.fallar().as_millis()).collect();
        assert_eq!(esperas, [100, 200, 400, 800, 1_000, 1_000, 1_000, 1_000]);
        assert!(!f.es_primero());
        f.reiniciar();
        assert!(f.es_primero());
    }

    #[test]
    fn una_racha_eterna_no_desborda() {
        let mut f = Freno { racha: u32::MAX };
        assert_eq!(f.fallar().as_millis(), 1_000);
    }
}
