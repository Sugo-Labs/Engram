//! El diario del bróker: los sucesos JSON que leen las pruebas (los mismos que el `.mjs` escribía
//! por stdout), con espera con plazo.

use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use engram_motor::json::{Objeto, Valor};
use engram_motor::sincro::bloquear;

use super::texto;

/// Lista de sucesos con aviso a quien espera. Cada suceso es `{"evento":..., "t":..., ...datos}`.
pub struct Sucesos {
    lista: Mutex<Vec<Valor>>,
    aviso: Condvar,
    /// Origen de `t`: el `performance.now()` del `.mjs` (ms monotónicos desde el arranque).
    inicio: Instant,
}

impl Sucesos {
    pub fn nuevo() -> Sucesos {
        Sucesos {
            lista: Mutex::new(Vec::new()),
            aviso: Condvar::new(),
            inicio: Instant::now(),
        }
    }

    /// Anota `evento` con los campos del objeto `datos` detrás de `evento` y `t` (ms con tres
    /// decimales: la medida de 7.6 cronometra con él).
    pub fn emitir(&self, evento: &str, datos: Valor) {
        let mut o = Objeto::new();
        o.insertar("evento", Valor::Texto(evento.to_owned()));
        let ms = self.inicio.elapsed().as_secs_f64() * 1000.0;
        o.insertar("t", Valor::Numero((ms * 1000.0).round() / 1000.0));
        if let Valor::Objeto(campos) = datos {
            for (clave, valor) in campos.iter() {
                o.insertar(clave, valor.clone());
            }
        }
        bloquear(&self.lista).push(Valor::Objeto(o));
        self.aviso.notify_all();
    }

    /// Espera hasta que la lista cumpla `cond` o venza `plazo`.
    pub fn esperar(&self, plazo: Duration, cond: impl Fn(&[Valor]) -> bool) -> bool {
        let limite = Instant::now() + plazo;
        let mut lista = bloquear(&self.lista);
        // Cota: cada vuelta espera como mucho lo que queda de `plazo`.
        loop {
            if cond(&lista) {
                return true;
            }
            let ahora = Instant::now();
            if ahora >= limite {
                return false;
            }
            lista = self
                .aviso
                .wait_timeout(lista, limite - ahora)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Copia de los sucesos `evento` hasta ahora.
    pub fn de(&self, evento: &str) -> Vec<Valor> {
        bloquear(&self.lista)
            .iter()
            .filter(|v| texto(v, "evento") == evento)
            .cloned()
            .collect()
    }
}
