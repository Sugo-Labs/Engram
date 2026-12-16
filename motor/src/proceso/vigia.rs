//! Vigilancia de «ha muerto alguno de estos procesos», en un hilo propio y sin espera activa.
//!
//! Hilo (rust.md B.7): dueño, el [`Vigia`] que lo lanza; no lee ni escribe colas, solo llama UNA
//! vez a la función que se le da con el primer proceso que muere y termina; se le ordena parar
//! soltando el [`Vigia`] (que lo despierta y lo espera); si muriera por un pánico, simplemente
//! deja de vigilar (quien lo usa sigue como sin vigilancia).
//!
//! Cómo espera cada sistema:
//! - Windows: abre un manejador de cada proceso al lanzar la vigilancia (el manejador apunta a ESE
//!   proceso aunque su PID se reutilice) y duerme en `WaitForMultipleObjects` sobre todos ellos más
//!   un evento de parada. Despierta solo cuando muere uno o se le pide parar; la espera se renueva
//!   cada minuto para que ninguna espera sea infinita.
//! - Unix: no hay manejadores de proceso ajeno, así que sondea cada [`SONDEO`] con `kill(pid, 0)` (y,
//!   en Linux, el instante de arranque de `/proc`, contra la reutilización de PID). Duerme en la cola
//!   de parada, así que soltar el [`Vigia`] lo despierta al momento.
//!
//! Un proceso que ya murió (o cuyo PID ya es de otro) al lanzar la vigilancia se avisa enseguida;
//! uno que no se puede vigilar (de otro usuario en Windows, consulta fallida) se omite.

use super::vida::Proceso;
use std::thread::JoinHandle;
#[cfg(unix)]
use std::time::Duration;

/// Intervalo del sondeo en Unix: un segundo de retraso al detectar una muerte es irrelevante para
/// quien vigila (un oído que sale un segundo tarde) y el coste por vuelta es una llamada al sistema
/// (y una lectura de `/proc` en Linux) por proceso.
#[cfg(unix)]
const SONDEO: Duration = Duration::from_secs(1);

/// Tope de cada espera de Windows: se renueva en bucle, solo para que ninguna espera sea infinita.
#[cfg(windows)]
const ESPERA_MS: u32 = 60_000;

/// Vigilancia en marcha. Soltarla la para (despierta al hilo y lo espera).
pub struct Vigia {
    #[cfg(windows)]
    parada: Option<std::sync::Arc<super::sistema_windows::Manejador>>,
    #[cfg(unix)]
    parada: Option<std::sync::mpsc::SyncSender<()>>,
    hilo: Option<JoinHandle<()>>,
}

impl Vigia {
    /// Empieza a vigilar `procesos` y llama a `al_morir`, desde el hilo vigía y una sola vez, con el
    /// primero que muere. Con la lista vacía no lanza nada (nunca avisa).
    ///
    /// # Errors
    ///
    /// Si el sistema no deja crear el hilo (o, en Windows, el evento de parada).
    pub fn lanzar<F>(procesos: &[Proceso], al_morir: F) -> std::io::Result<Vigia>
    where
        F: FnOnce(Proceso) + Send + 'static,
    {
        if procesos.is_empty() {
            return Ok(Vigia {
                parada: None,
                hilo: None,
            });
        }
        lanzar_sistema(procesos, al_morir)
    }
}

impl Drop for Vigia {
    fn drop(&mut self) {
        #[cfg(windows)]
        if let Some(evento) = &self.parada {
            evento.senalar();
        }
        // En Unix, soltar el emisor desconecta la cola de parada y despierta al hilo.
        #[cfg(unix)]
        drop(self.parada.take());
        if let Some(h) = self.hilo.take() {
            // El hilo despierta enseguida (evento o cola desconectada): esperarlo no cuelga.
            let _ = h.join();
        }
    }
}

#[cfg(windows)]
fn lanzar_sistema<F>(procesos: &[Proceso], al_morir: F) -> std::io::Result<Vigia>
where
    F: FnOnce(Proceso) + Send + 'static,
{
    use super::sistema_windows::{
        abrir, esperar_cualquiera, evento, Apertura, Despertar, Manejador, Uso,
    };
    use std::sync::Arc;
    /// Límite de manejadores de `WaitForMultipleObjects` (64) menos el evento de parada.
    const MAXIMO: usize = 63;
    let evento = Arc::new(evento().ok_or_else(std::io::Error::last_os_error)?);
    let mut vigilados: Vec<(Proceso, Manejador)> = Vec::new();
    let mut muerto = None;
    for p in procesos.iter().take(MAXIMO) {
        match abrir(p.pid, Uso::Vigilar) {
            Apertura::Abierto(m) if p.coincide(m.creacion()) => vigilados.push((*p, m)),
            // Su PID ya es de otro proceso, o ya no existe: murió antes de empezar a vigilar.
            Apertura::Abierto(_) | Apertura::NoExiste => {
                muerto = Some(*p);
                break;
            }
            Apertura::SinPermiso | Apertura::Fallo => {}
        }
    }
    let parada = Arc::clone(&evento);
    let hilo = std::thread::Builder::new()
        .name("proceso-vigia".to_string())
        .spawn(move || {
            if let Some(p) = muerto {
                al_morir(p);
                return;
            }
            let mut esperables: Vec<&Manejador> = vigilados.iter().map(|(_, m)| m).collect();
            esperables.push(&parada);
            loop {
                match esperar_cualquiera(&esperables, ESPERA_MS) {
                    Despertar::Senalado(i) => {
                        // El último es el evento de parada.
                        if let Some((p, _)) = vigilados.get(i) {
                            al_morir(*p);
                        }
                        return;
                    }
                    Despertar::Vencio => {}
                    Despertar::Fallo => return,
                }
            }
        })?;
    Ok(Vigia {
        parada: Some(evento),
        hilo: Some(hilo),
    })
}

#[cfg(unix)]
fn lanzar_sistema<F>(procesos: &[Proceso], al_morir: F) -> std::io::Result<Vigia>
where
    F: FnOnce(Proceso) + Send + 'static,
{
    use std::sync::mpsc::{sync_channel, RecvTimeoutError};
    // Capacidad 1: nadie envía nada por ella; solo se suelta el emisor para despertar al hilo.
    let (parar, parada) = sync_channel::<()>(1);
    let procesos = procesos.to_vec();
    let hilo = std::thread::Builder::new()
        .name("proceso-vigia".to_string())
        .spawn(move || loop {
            if let Some(p) = procesos
                .iter()
                .find(|p| super::vida::vive(**p) == Some(false))
            {
                al_morir(*p);
                return;
            }
            match parada.recv_timeout(SONDEO) {
                Err(RecvTimeoutError::Timeout) => {}
                Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
            }
        })?;
    Ok(Vigia {
        parada: Some(parar),
        hilo: Some(hilo),
    })
}

#[cfg(test)]
mod pruebas {
    use super::super::pruebas_hijos::{es_hijo, orden_de_hijo};
    use super::super::vida::identificar;
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use std::sync::mpsc::sync_channel;
    use std::time::{Duration, Instant};

    #[test]
    #[ignore = "hijo de las pruebas de la vigilancia"]
    fn hijo_dormido() {
        if es_hijo() {
            // Se corta solo: si la prueba muere antes de matarlo, no queda vivo para siempre.
            std::thread::sleep(Duration::from_secs(60));
            std::process::exit(0);
        }
    }

    /// Al morir el proceso vigilado salta, con él; mientras vive, no.
    #[test]
    fn salta_al_morir_el_vigilado_y_no_antes() {
        let c = Carpeta::nueva();
        let mut hijo = orden_de_hijo("proceso::vigia::pruebas::hijo_dormido", c.ruta())
            .spawn()
            .unwrap();
        let p = identificar(hijo.id()).unwrap();
        let yo = identificar(std::process::id()).unwrap();
        let (tx, rx) = sync_channel(1);
        let vigia = Vigia::lanzar(&[yo, p], move |m| {
            let _ = tx.send(m);
        })
        .unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        hijo.kill().unwrap();
        hijo.wait().unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(20)).unwrap(), p);
        drop(vigia);
    }

    /// Un proceso ya muerto al lanzar la vigilancia se avisa enseguida.
    #[test]
    fn un_vigilado_ya_muerto_se_avisa_al_momento() {
        let c = Carpeta::nueva();
        let mut hijo = orden_de_hijo("proceso::vigia::pruebas::hijo_dormido", c.ruta())
            .spawn()
            .unwrap();
        let p = identificar(hijo.id()).unwrap();
        hijo.kill().unwrap();
        hijo.wait().unwrap();
        let (tx, rx) = sync_channel(1);
        let _vigia = Vigia::lanzar(&[p], move |m| {
            let _ = tx.send(m);
        })
        .unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), p);
    }

    /// Soltar la vigilancia la para enseguida y sin avisar; con la lista vacía no hay hilo.
    #[test]
    fn soltarla_la_para_al_momento_sin_avisar() {
        let yo = identificar(std::process::id()).unwrap();
        let (tx, rx) = sync_channel(1);
        let vigia = Vigia::lanzar(&[yo], move |m| {
            let _ = tx.send(m);
        })
        .unwrap();
        let inicio = Instant::now();
        drop(vigia);
        assert!(inicio.elapsed() < Duration::from_secs(5));
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        let vacia = Vigia::lanzar(&[], |_| {}).unwrap();
        assert!(vacia.hilo.is_none());
    }
}
