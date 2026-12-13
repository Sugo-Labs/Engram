//! Orden de envío al demonio de las peticiones que el cliente MCP lanza sin esperar.
//!
//! CAUSA RAÍZ: cada petición que va al demonio se atiende en su propio hilo (una herramienta
//! lenta no debe bloquear a las demás), y los hilos se pelean por la conexión: dos
//! `tools/call` pipelineadas (`handoff set` y `handoff get`, `pending add` y `list`) podían
//! llegar al demonio invertidas y el segundo no ver lo que hizo el primero. En Node cada
//! petición escribía su línea en el momento de llegar y el orden se conservaba. Aquí el
//! lector reparte un TURNO por orden de llegada y cada hilo espera el suyo para ENVIAR; en
//! cuanto su petición ha salido entera libera el turno (sin esperar la respuesta), de modo
//! que las respuestas siguen siendo concurrentes y solo se serializa la escritura.
//!
//! Puerta pública: [`Turnos`], [`Turno`].

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, PoisonError};

/// Reparto de turnos de envío.
#[derive(Default)]
pub struct Turnos {
    emitidos: AtomicU64,
    /// Turno que toca ahora.
    actual: Mutex<u64>,
    cambio: Condvar,
}

impl Turnos {
    /// Reserva el siguiente turno. Hay que llamar a [`Turnos::esperar`] con él (aunque sea
    /// para soltarlo al instante): un turno reservado y nunca usado bloquearía a los demás.
    pub fn emitir(&self) -> u64 {
        self.emitidos.fetch_add(1, Ordering::SeqCst)
    }

    /// Espera a que sea el turno `ticket` y lo devuelve; se libera con [`Turno::liberar`] o
    /// al soltarlo.
    pub fn esperar(&self, ticket: u64) -> Turno<'_> {
        let mut actual = self.actual.lock().unwrap_or_else(PoisonError::into_inner);
        while *actual != ticket {
            actual = self
                .cambio
                .wait(actual)
                .unwrap_or_else(PoisonError::into_inner);
        }
        Turno {
            turnos: self,
            liberado: AtomicBool::new(false),
        }
    }
}

/// Un turno en poder de un hilo. Se libera una sola vez, a mano o al soltarlo.
pub struct Turno<'a> {
    turnos: &'a Turnos,
    liberado: AtomicBool,
}

impl Turno<'_> {
    /// Pasa el turno al siguiente. Idempotente.
    pub fn liberar(&self) {
        if !self.liberado.swap(true, Ordering::SeqCst) {
            *self
                .turnos
                .actual
                .lock()
                .unwrap_or_else(PoisonError::into_inner) += 1;
            self.turnos.cambio.notify_all();
        }
    }
}

impl Drop for Turno<'_> {
    fn drop(&mut self) {
        self.liberar();
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn los_turnos_se_ceden_en_el_orden_de_emision() {
        let turnos = Arc::new(Turnos::default());
        let salida = Arc::new(Mutex::new(Vec::new()));
        let tickets: Vec<u64> = (0..8).map(|_| turnos.emitir()).collect();
        let mut hilos = Vec::new();
        // Se lanzan al revés para que el orden no dependa del de arranque de los hilos.
        for &t in tickets.iter().rev() {
            let (turnos, salida) = (Arc::clone(&turnos), Arc::clone(&salida));
            hilos.push(std::thread::spawn(move || {
                let turno = turnos.esperar(t);
                salida.lock().unwrap().push(t);
                turno.liberar();
            }));
        }
        for h in hilos {
            h.join().unwrap();
        }
        assert_eq!(*salida.lock().unwrap(), (0..8).collect::<Vec<u64>>());
    }

    #[test]
    fn soltar_sin_liberar_cede_el_turno() {
        let turnos = Turnos::default();
        let (a, b) = (turnos.emitir(), turnos.emitir());
        drop(turnos.esperar(a));
        drop(turnos.esperar(b));
    }
}
