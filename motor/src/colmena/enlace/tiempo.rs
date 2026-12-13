//! El tiempo del enlace: el ÚNICO sitio por donde el tiempo real entra en el hilo de la Colmena.
//!
//! Dos lecturas con dos usos, ambas aquí: el reloj de pared (inyectado, [`Reloj`]) para lo que se
//! compara con fechas de fuera (el `exp` de los carnets, el instante de una entrega) y un reloj
//! monotónico (origen en el arranque del enlace) para plazos y temporizadores, que no puede saltar
//! hacia atrás si alguien cambia la hora del sistema. El núcleo los recibe juntos en un
//! [`Momento`] leído UNA vez por entrada; la red necesita `Instant`, y la conversión de un
//! milisegundo monotónico a `Instant` vive también aquí, para que nadie más lea `Instant::now()`.

use std::time::{Duration, Instant};

use crate::colmena::inyeccion::Reloj;
use crate::colmena::rele::sesion::Momento;

/// Reloj del enlace.
pub(super) struct Tiempo {
    origen: Instant,
    pared: Box<dyn Reloj + Send>,
}

impl Tiempo {
    /// Arranca el reloj monotónico ahora; la pared la pone quien aloja el enlace.
    pub(super) fn nuevo(pared: Box<dyn Reloj + Send>) -> Tiempo {
        Tiempo {
            origen: Instant::now(),
            pared,
        }
    }

    /// Milisegundos monotónicos desde el arranque del enlace.
    pub(super) fn monotono_ms(&self) -> u64 {
        u64::try_from(self.origen.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Milisegundos de pared desde la época.
    pub(super) fn pared_ms(&mut self) -> i64 {
        self.pared.ahora_ms()
    }

    /// El instante de una entrada, leído una vez.
    pub(super) fn momento(&mut self) -> Momento {
        Momento {
            monotono_ms: self.monotono_ms(),
            pared_ms: self.pared_ms(),
        }
    }

    /// El `Instant` de un milisegundo monotónico (para los plazos de la red). Un valor que no se
    /// puede representar se lleva al presente: vence en el acto, nunca espera de más.
    pub(super) fn instante(&self, monotono_ms: u64) -> Instant {
        self.origen
            .checked_add(Duration::from_millis(monotono_ms))
            .unwrap_or_else(Instant::now)
    }

    /// Un cronómetro en marcha, para medir cuánto tarda un paso del hilo (7.6 de la
    /// especificación: si un paso pasa de 50 ms hace falta un segundo hilo).
    pub(super) fn cronometro(&self) -> Cronometro {
        Cronometro(Instant::now())
    }
}

/// Cronómetro de resolución fina.
pub(super) struct Cronometro(Instant);

impl Cronometro {
    /// Microsegundos desde que se puso en marcha.
    pub(super) fn micros(&self) -> u64 {
        u64::try_from(self.0.elapsed().as_micros()).unwrap_or(u64::MAX)
    }
}
