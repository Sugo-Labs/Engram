//! Registro de las conexiones vivas del demonio.
//!
//! Guarda lo mínimo que el resto necesita saber de cada conexión: poder cerrarla desde otro hilo
//! (apagado, entrega de un toque) y si es PASIVA. Una conexión pasiva es un «oído»: espera un
//! empuje del demonio durante horas y no cuenta como cliente a efectos de la descarga de modelos
//! (un oído por sesión abierta mantendría los modelos residentes todo el día sin que nadie pida nada).
//!
//! Cuenta también los hilos del demonio (aceptación y una por conexión) para que el apagado pueda
//! esperar a que terminen y las pruebas de carga comprueben que no hay fugas.
//!
//! Puerta pública: [`Conexiones`], [`GuardaHilo`].

use crate::plazos::limite_tras;
use crate::sincro::bloquear;
use crate::tuberia::transporte::Conexion;
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Entrada {
    conexion: Arc<Conexion>,
    pasiva: bool,
}

#[derive(Default)]
struct Mapa {
    siguiente: u64,
    vivas: HashMap<u64, Entrada>,
}

/// Conexiones vivas y contador de hilos.
#[derive(Default)]
pub struct Conexiones {
    mapa: Mutex<Mapa>,
    hilos: Arc<AtomicUsize>,
}

/// Marca de un hilo del demonio: el contador baja al soltarla, también si el hilo termina por
/// pánico. Es dueña de su referencia al contador para poder viajar al hilo que la lleva: el
/// contador debe subir ANTES de lanzarlo, o el apagado podría ver cero con un hilo a punto de nacer.
pub struct GuardaHilo {
    contador: Arc<AtomicUsize>,
}

impl Drop for GuardaHilo {
    fn drop(&mut self) {
        self.contador.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Conexiones {
    /// Registro vacío.
    pub fn new() -> Self {
        Self::default()
    }

    /// Admite una conexión si no se ha alcanzado `maximo` (cuentan también las no autenticadas y
    /// las pasivas). Devuelve su identificador, o `None` si hay que rechazarla.
    pub fn admitir(&self, conexion: Arc<Conexion>, maximo: usize) -> Option<u64> {
        let mut m = bloquear(&self.mapa);
        if m.vivas.len() >= maximo {
            return None;
        }
        m.siguiente += 1;
        let id = m.siguiente;
        m.vivas.insert(
            id,
            Entrada {
                conexion,
                pasiva: false,
            },
        );
        Some(id)
    }

    /// Da de baja una conexión (al terminar su hilo).
    pub fn quitar(&self, id: u64) {
        bloquear(&self.mapa).vivas.remove(&id);
    }

    /// Pasa una conexión a modo pasivo (oído registrado).
    pub fn marcar_pasiva(&self, id: u64) {
        if let Some(e) = bloquear(&self.mapa).vivas.get_mut(&id) {
            e.pasiva = true;
        }
    }

    /// Conexiones vivas, pasivas incluidas.
    pub fn total(&self) -> usize {
        bloquear(&self.mapa).vivas.len()
    }

    /// Conexiones pasivas.
    pub fn pasivas(&self) -> usize {
        bloquear(&self.mapa)
            .vivas
            .values()
            .filter(|e| e.pasiva)
            .count()
    }

    /// Clientes a efectos de la descarga: todas menos las pasivas (se cuentan también las
    /// que aún no se han autenticado: un cliente que está saludando ya va a pedir algo).
    pub fn activas(&self) -> usize {
        let m = bloquear(&self.mapa);
        m.vivas.values().filter(|e| !e.pasiva).count()
    }

    /// Cierra todas las conexiones (apagado). No espera a sus hilos: ver [`Conexiones::esperar_hilos`].
    pub fn cerrar_todas(&self) {
        // Se copian las referencias y se cierra SIN el cerrojo tomado: cerrar despierta a hilos
        // que, al terminar, vuelven a tomarlo para darse de baja.
        let todas: Vec<Arc<Conexion>> = bloquear(&self.mapa)
            .vivas
            .values()
            .map(|e| Arc::clone(&e.conexion))
            .collect();
        for c in todas {
            c.cerrar();
        }
    }

    /// Registra un hilo del demonio; el contador baja cuando se suelta la guarda.
    pub fn nuevo_hilo(&self) -> GuardaHilo {
        self.hilos.fetch_add(1, Ordering::SeqCst);
        GuardaHilo {
            contador: Arc::clone(&self.hilos),
        }
    }

    /// Hilos del demonio vivos ahora mismo (aceptación y conexiones).
    pub fn hilos(&self) -> usize {
        self.hilos.load(Ordering::SeqCst)
    }

    /// Espera a que no quede ningún hilo, hasta `tope`. Devuelve si lo consiguió.
    ///
    /// Sondeo cada 5 ms y no una variable de condición: solo lo usa el apagado y las pruebas,
    /// y un contador atómico que se decrementa en un `Drop` no avisa a nadie.
    pub fn esperar_hilos(&self, tope: Duration) -> bool {
        let limite = limite_tras(Instant::now(), tope);
        while self.hilos() > 0 {
            if Instant::now() >= limite {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }
}
