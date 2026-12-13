//! Señales de cierre: `Ctrl+C` y `SIGINT`/`SIGTERM` piden un apagado ordenado en vez de matar
//! el proceso a mitad de una petición.
//!
//! Por qué importa: un demonio matado sin limpieza deja el testigo y (en Unix) el socket en
//! disco; el siguiente arranque tiene que reciclarlos. Con el apagado ordenado se borran los dos
//! (solo si siguen siendo nuestros) y los clientes reciben el cierre limpio.
//!
//! El manejador de una señal solo puede hacer lo que es seguro en ese contexto: aquí, UNA
//! escritura atómica en una variable estática. No registra, no toma cerrojos, no reserva memoria.
//! Quien espera ([`pendiente`], consultada por el hilo principal cada pocos milisegundos) hace el
//! resto. Se sondea y no se bloquea porque despertar a un hilo desde un manejador de señal sin
//! cerrojos ni variables de condición exige una tubería auxiliar, y el coste de consultar una
//! variable atómica cada 100 ms no se nota.
//!
//! En Windows no existe `SIGTERM`: el cierre limpio llega por `admin.shutdown` (lo que usa
//! `service stop`) y por los eventos de la consola (`Ctrl+C`, `Ctrl+Break`, cierre de la ventana).
//!
//! Es estado del PROCESO, así que lo instala solo la cáscara (`servir_proceso`), nunca la
//! biblioteca: las pruebas arrancan muchos demonios en un mismo proceso.
//!
//! Puerta pública: [`instalar`], [`pendiente`].

#![expect(
    unsafe_code,
    reason = "frontera con el sistema operativo: registro de manejadores de señal y de la rutina de consola"
)]

use std::sync::atomic::{AtomicI32, Ordering};

/// 0 = nada pendiente; si no, el código de la señal recibida.
static RECIBIDA: AtomicI32 = AtomicI32::new(0);

const SIGINT: i32 = 2;
const SIGTERM: i32 = 15;

/// Instala los manejadores de cierre. Idempotente.
pub fn instalar() {
    instalar_sistema();
}

/// Nombre de la señal recibida desde la última consulta, si hubo alguna (y la consume).
pub fn pendiente() -> Option<&'static str> {
    match RECIBIDA.swap(0, Ordering::SeqCst) {
        0 => None,
        SIGTERM => Some("SIGTERM"),
        _ => Some("SIGINT"),
    }
}

#[cfg(unix)]
fn instalar_sistema() {
    extern "C" fn al_recibir(numero: i32) {
        RECIBIDA.store(numero, Ordering::SeqCst);
    }
    extern "C" {
        fn signal(numero: i32, manejador: extern "C" fn(i32)) -> usize;
    }
    // SAFETY: `signal` registra una función `extern "C"` que solo hace una escritura atómica en
    // una variable estática, segura en un manejador de señal. Los dos números son señales
    // válidas y reiniciables. El valor devuelto (el manejador anterior) no se necesita.
    unsafe {
        signal(SIGINT, al_recibir);
        signal(SIGTERM, al_recibir);
    }
}

#[cfg(windows)]
fn instalar_sistema() {
    extern "system" fn al_recibir(evento: u32) -> i32 {
        // CTRL_C_EVENT 0, CTRL_BREAK_EVENT 1, CTRL_CLOSE_EVENT 2, CTRL_LOGOFF_EVENT 5,
        // CTRL_SHUTDOWN_EVENT 6: todos piden terminar; se cuentan como una interrupción.
        match evento {
            0 | 1 | 2 | 5 | 6 => {
                RECIBIDA.store(SIGINT, Ordering::SeqCst);
                1
            }
            _ => 0,
        }
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(manejador: extern "system" fn(u32) -> i32, anadir: i32) -> i32;
    }
    // SAFETY: registra una función `extern "system"` que solo hace una escritura atómica en una
    // variable estática. El sistema la llama desde un hilo propio, lo que es seguro por lo anterior.
    unsafe {
        SetConsoleCtrlHandler(al_recibir, 1);
    }
}
