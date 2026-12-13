//! El diagnóstico de entorno que sirve `GET /api/doctor`: acotado en tiempo, cacheado y de un solo
//! vuelo. Es COSTOSO (sondea el controlador de la gráfica), y la pestaña «Entorno» lo pide cada vez
//! que se abre o se refresca.
//!
//! Reglas (las de Node, portadas):
//! - caché en memoria de [`TTL`] (5 min): los aciertos responden `cached: true` sin recalcular;
//! - los errores NO se cachean: un fallo transitorio se reintenta al refrescar;
//! - tope de [`PLAZO`] (20 s): pasado, el panel recibe el error y no se queda colgado.
//!
//! Diferencia de diseño: Node lanzaba un proceso hijo y lo mataba al agotar el plazo; aquí el
//! diagnóstico es del propio proceso, y un hilo no se puede matar. Por eso el cálculo corre en un
//! hilo propio (la conexión espera con tope, no el aceptador) y hay UN SOLO vuelo: mientras un
//! cálculo siga en marcha, una petición nueva recibe un error claro en vez de apilar otro hilo
//! sobre un controlador que quizá está atascado. Si el cálculo atrasado termina, su resultado
//! queda en caché igualmente.
//!
//! Puerta pública: [`ServicioDoctor`], con [`TTL`], [`PLAZO`] y el tipo [`Proveedor`].

use crate::json::Valor;
use crate::panico;
use crate::sincro::bloquear;
use std::sync::mpsc::{sync_channel, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Vigencia de la caché (`DOCTOR_CACHE_TTL_MS` de Node).
pub(super) const TTL: Duration = Duration::from_secs(5 * 60);

/// Tope de un cálculo (`DOCTOR_SPAWN_TIMEOUT_MS` de Node).
pub(super) const PLAZO: Duration = Duration::from_secs(20);

/// Quién calcula el diagnóstico: devuelve el JSON o el texto del fallo.
pub(super) type Proveedor = dyn Fn() -> Result<Valor, String> + Send + Sync;

#[derive(Default)]
struct Interior {
    /// Último diagnóstico bueno y cuándo se obtuvo.
    cache: Option<(Instant, Valor)>,
    /// ¿Hay un cálculo en marcha (aunque ya nadie lo espere)?
    en_curso: bool,
}

/// Servicio de diagnóstico con caché y de un solo vuelo.
pub(super) struct ServicioDoctor {
    proveedor: Arc<Proveedor>,
    ttl: Duration,
    plazo: Duration,
    interior: Arc<Mutex<Interior>>,
}

impl ServicioDoctor {
    /// Servicio con los topes de producción.
    pub(super) fn nuevo(proveedor: Arc<Proveedor>) -> ServicioDoctor {
        ServicioDoctor::con_topes(proveedor, TTL, PLAZO)
    }

    /// Servicio con topes propios (las pruebas usan milisegundos).
    pub(super) fn con_topes(
        proveedor: Arc<Proveedor>,
        ttl: Duration,
        plazo: Duration,
    ) -> ServicioDoctor {
        ServicioDoctor {
            proveedor,
            ttl,
            plazo,
            interior: Arc::new(Mutex::new(Interior::default())),
        }
    }

    /// El diagnóstico y si salió de la caché.
    ///
    /// # Errors
    /// El texto que enseña el panel: fallo del cálculo, plazo agotado o cálculo anterior aún en
    /// marcha.
    pub(super) fn consultar(&self) -> Result<(Valor, bool), String> {
        {
            let mut i = bloquear(&self.interior);
            if let Some((cuando, doctor)) = &i.cache {
                if cuando.elapsed() < self.ttl {
                    return Ok((doctor.clone(), true));
                }
            }
            if i.en_curso {
                return Err(
                    "el diagnóstico anterior sigue en curso; vuelve a intentarlo en unos segundos"
                        .to_string(),
                );
            }
            i.en_curso = true;
        }
        // Capacidad 1: el cálculo entrega UN resultado y nunca se bloquea entregándolo, aunque el
        // panel ya no espere (rust.md B.3, auditoría 09/12, M1-14).
        let (tx, rx) = sync_channel(1);
        let proveedor = Arc::clone(&self.proveedor);
        let interior = Arc::clone(&self.interior);
        let lanzado = std::thread::Builder::new()
            .name("engram-rest-doctor".to_string())
            .spawn(move || {
                // Un pánico del cálculo no puede dejar `en_curso` clavado: el servicio quedaría
                // inservible hasta reiniciar el demonio.
                // La causa (auditoría 09/12, M1-09) viaja en el error: este servicio no tiene
                // registro propio y el panel es quien lo enseña.
                let r = panico::capturar(|| proveedor()).unwrap_or_else(|causa| {
                    Err(format!("el diagnóstico falló de forma inesperada: {causa}"))
                });
                {
                    let mut i = bloquear(&interior);
                    i.en_curso = false;
                    if let Ok(doctor) = &r {
                        i.cache = Some((Instant::now(), doctor.clone()));
                    }
                }
                // Si el panel ya no espera (plazo agotado), el envío falla y no importa: el
                // resultado bueno ya quedó en la caché.
                let _ = tx.try_send(r);
            });
        if let Err(e) = lanzado {
            bloquear(&self.interior).en_curso = false;
            return Err(format!("no se pudo lanzar el diagnóstico: {e}"));
        }
        match rx.recv_timeout(self.plazo) {
            Ok(Ok(doctor)) => Ok((doctor, false)),
            Ok(Err(e)) => Err(e),
            Err(RecvTimeoutError::Timeout) => Err(format!(
                "el diagnóstico superó el plazo de {} s",
                self.plazo.as_secs().max(1)
            )),
            Err(RecvTimeoutError::Disconnected) => {
                Err("el diagnóstico terminó sin resultado".to_string())
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::objeto;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::channel;

    fn contador(
        resultado: impl Fn(usize) -> Result<Valor, String> + Send + Sync + 'static,
    ) -> (Arc<Proveedor>, Arc<AtomicUsize>) {
        let llamadas = Arc::new(AtomicUsize::new(0));
        let l = Arc::clone(&llamadas);
        let proveedor: Arc<Proveedor> =
            Arc::new(move || resultado(l.fetch_add(1, Ordering::SeqCst) + 1));
        (proveedor, llamadas)
    }

    #[test]
    fn cachea_los_aciertos_y_no_los_errores() {
        let (p, llamadas) = contador(|n| {
            if n == 1 {
                Err("transitorio".to_string())
            } else {
                Ok(objeto([("n", Valor::Numero(n as f64))]))
            }
        });
        let s = ServicioDoctor::nuevo(p);
        assert_eq!(s.consultar().unwrap_err(), "transitorio");
        let (v, cacheado) = s.consultar().unwrap();
        assert!(!cacheado);
        assert_eq!(v.campo("n").and_then(Valor::como_numero), Some(2.0));
        let (v, cacheado) = s.consultar().unwrap();
        assert!(cacheado);
        assert_eq!(v.campo("n").and_then(Valor::como_numero), Some(2.0));
        assert_eq!(
            llamadas.load(Ordering::SeqCst),
            2,
            "el error no se cacheó y el acierto sí"
        );
    }

    #[test]
    fn la_cache_caduca() {
        let (p, llamadas) = contador(|n| Ok(Valor::Numero(n as f64)));
        let s = ServicioDoctor::con_topes(p, Duration::from_millis(30), PLAZO);
        s.consultar().unwrap();
        std::thread::sleep(Duration::from_millis(60));
        let (_, cacheado) = s.consultar().unwrap();
        assert!(!cacheado);
        assert_eq!(llamadas.load(Ordering::SeqCst), 2);
    }

    /// El vuelo se sincroniza con señales, no con el reloj: con la máquina cargada el hilo puede
    /// tardar más que el plazo en arrancar, y una espera fija decidiría el resultado de la
    /// prueba en vez del producto. El cálculo avisa de que ha arrancado y no termina hasta que
    /// la prueba lo libera, así que «un solo vuelo» se comprueba sin depender de ningún plazo.
    #[test]
    fn el_plazo_corta_la_espera_y_hay_un_solo_vuelo() {
        let (arrancado_tx, arrancado_rx) = channel::<()>();
        let (liberar_tx, liberar_rx) = channel::<()>();
        let liberar_rx = Mutex::new(liberar_rx);
        let (p, llamadas) = contador(move |_| {
            let _ = arrancado_tx.send(());
            // Tope de seguridad: si la prueba falla antes de liberar, el hilo no queda colgado.
            let _ = bloquear(&liberar_rx).recv_timeout(Duration::from_secs(30));
            Ok(Valor::Nulo)
        });
        let s = ServicioDoctor::con_topes(p, TTL, Duration::from_millis(50));
        let e = s.consultar().unwrap_err();
        assert!(e.contains("plazo"), "{e}");
        // El cálculo atrasado sigue vivo: no se lanza otro encima.
        let e = s.consultar().unwrap_err();
        assert!(e.contains("sigue en curso"), "{e}");
        arrancado_rx
            .recv_timeout(Duration::from_secs(30))
            .expect("el vuelo debe arrancar");
        assert_eq!(llamadas.load(Ordering::SeqCst), 1);
        // Al terminar, su resultado queda en caché.
        liberar_tx.send(()).unwrap();
        let limite = Instant::now() + Duration::from_secs(30);
        loop {
            match s.consultar() {
                Ok((_, cacheado)) => {
                    assert!(cacheado);
                    break;
                }
                Err(e) => {
                    assert!(e.contains("sigue en curso"), "{e}");
                    assert!(Instant::now() < limite, "el vuelo no terminó");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
        assert_eq!(llamadas.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn un_panico_no_deja_el_servicio_clavado() {
        let (p, _) = contador(|n| {
            if n == 1 {
                std::panic::resume_unwind(Box::new("fallo inducido".to_string()));
            }
            Ok(Valor::Nulo)
        });
        let s = ServicioDoctor::nuevo(p);
        assert!(s.consultar().is_err());
        assert!(s.consultar().is_ok());
    }
}
