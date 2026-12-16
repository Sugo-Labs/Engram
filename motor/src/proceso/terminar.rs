//! Terminar un proceso concreto y confirmar que ha muerto: dueño ÚNICO de esa regla (antes el
//! servicio de Windows lanzaba su propio `taskkill`).
//!
//! Se termina a la identidad ([`Proceso`]), no al número: si el PID ya es de otro proceso (el
//! original murió y el sistema reutilizó su número), no se toca nada y se da por terminado. Así
//! nunca se mata a un desconocido por llegar tarde.
//!
//! - Windows: `TerminateProcess` sobre un manejador abierto (el mismo que confirma su identidad) y
//!   espera, con el tope, a que el manejador se señale.
//! - Unix: primero `SIGTERM` (deja al proceso cerrar con limpieza) y, si a mitad del tope sigue vivo,
//!   `SIGKILL`; se confirma sondeando con la identidad.

use super::vida::{vive, Proceso};
use std::time::Duration;

/// Termina `p` y espera, como mucho `tope`, a confirmar que ya no vive. `true` si ya no vive (lo
/// terminó esta llamada, ya había muerto o su PID es ahora de otro); `false` si sigue vivo al
/// vencer el tope o el sistema no deja terminarlo.
pub fn terminar(p: Proceso, tope: Duration) -> bool {
    terminar_sistema(p, tope)
}

#[cfg(windows)]
fn terminar_sistema(p: Proceso, tope: Duration) -> bool {
    use super::sistema_windows::{abrir, Apertura, Uso};
    match abrir(p.pid, Uso::Terminar) {
        Apertura::Abierto(m) => {
            if m.terminado() == Some(true) || !p.coincide(m.creacion()) {
                return true;
            }
            let ms = u32::try_from(tope.as_millis()).unwrap_or(u32::MAX - 1);
            // Si `TerminateProcess` falla porque el proceso ya estaba saliendo, la espera lo
            // confirma igual.
            m.terminar();
            m.esperar_ms(ms) == Some(true)
        }
        Apertura::NoExiste => true,
        Apertura::SinPermiso | Apertura::Fallo => vive(p) == Some(false),
    }
}

#[cfg(unix)]
fn terminar_sistema(p: Proceso, tope: Duration) -> bool {
    use super::sistema_unix::{senalar, SIGKILL, SIGTERM};
    use std::time::Instant;
    /// Intervalo del sondeo de confirmación.
    const SONDEO: Duration = Duration::from_millis(50);
    let inicio = Instant::now();
    let mitad = tope / 2;
    let mut forzado = false;
    if vive(p) == Some(false) {
        return true;
    }
    senalar(p.pid, SIGTERM);
    loop {
        if vive(p) == Some(false) {
            return true;
        }
        let pasado = inicio.elapsed();
        if pasado >= tope {
            return false;
        }
        if !forzado && pasado >= mitad {
            forzado = true;
            // Se vuelve a comprobar la identidad justo antes: entre tanto pudo morir y el PID
            // pasar a otro proceso.
            if vive(p) == Some(false) {
                return true;
            }
            senalar(p.pid, SIGKILL);
        }
        std::thread::sleep(SONDEO);
    }
}

#[cfg(test)]
mod pruebas {
    use super::super::pruebas_hijos::{es_hijo, orden_de_hijo};
    use super::super::vida::identificar;
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;

    #[test]
    #[ignore = "hijo de las pruebas de terminar"]
    fn hijo_dormido() {
        if es_hijo() {
            // Se corta solo: si la prueba no lo termina, no queda vivo para siempre.
            std::thread::sleep(Duration::from_secs(60));
            std::process::exit(0);
        }
    }

    /// Lanza al hijo dormido y deja su espera en un hilo aparte: así un hijo terminado se recoge
    /// enseguida (en Unix no queda zombi, que `kill` seguiría viendo) y la prueba no lo espera.
    fn dormido(c: &Carpeta) -> (Proceso, std::thread::JoinHandle<()>) {
        let mut hijo = orden_de_hijo("proceso::terminar::pruebas::hijo_dormido", c.ruta())
            .spawn()
            .unwrap();
        let p = identificar(hijo.id()).unwrap();
        let recogedor = std::thread::spawn(move || {
            let _ = hijo.wait();
        });
        (p, recogedor)
    }

    #[test]
    fn termina_un_proceso_vivo_y_lo_confirma_y_uno_ya_muerto_cuenta_como_terminado() {
        let c = Carpeta::nueva();
        let (p, recogedor) = dormido(&c);
        assert_eq!(vive(p), Some(true));
        assert!(terminar(p, Duration::from_secs(20)));
        recogedor.join().unwrap();
        assert_eq!(vive(p), Some(false));
        assert!(terminar(p, Duration::from_secs(5)), "ya muerto");
    }

    /// Un PID que hoy es de OTRO arranque no se toca: el que se pidió terminar ya no existe.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn un_pid_con_otro_arranque_no_se_toca() {
        let c = Carpeta::nueva();
        let (p, recogedor) = dormido(&c);
        let otro = Proceso {
            pid: p.pid,
            arranque: p.arranque.map(|a| a.wrapping_sub(50_000_000)),
        };
        assert!(terminar(otro, Duration::from_secs(5)));
        assert_eq!(vive(p), Some(true), "el proceso real sigue vivo");
        assert!(terminar(p, Duration::from_secs(20)));
        recogedor.join().unwrap();
    }
}
