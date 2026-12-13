//! Temporizador de un solo disparo y reprogramable, con UN hilo propio.
//!
//! Por qué un hilo y no uno por armado: la descarga por inactividad se re-arma en el cierre de
//! cada conexión (con una carga de miles de conexiones por segundo serían miles de hilos que
//! nacen y mueren) y es idempotente (armar sobre algo ya armado lo sustituye). Con un único hilo
//! dormido sobre una variable de condición, armar y cancelar son una asignación y un aviso.
//!
//! El hilo duerme hasta el vencimiento sin sondear. Al vencer, suelta el cerrojo ANTES de
//! ejecutar la acción: así la acción puede volver a armar el temporizador (el reintento por
//! despachos en vuelo) sin interbloquearse. Un pánico en la acción se captura: un temporizador
//! muerto dejaría el demonio sin descarga hasta el siguiente reinicio, en silencio.
//!
//! Puerta pública: [`Temporizador`].

use crate::panico;
use crate::plazos::instante_tras;
use crate::sincro::bloquear;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

struct Plan {
    vence: Option<Instant>,
    parar: bool,
}

struct Compartido {
    plan: Mutex<Plan>,
    despertar: Condvar,
}

/// Temporizador reprogramable de un disparo.
pub struct Temporizador {
    compartido: Arc<Compartido>,
    hilo: Mutex<Option<JoinHandle<()>>>,
}

impl Temporizador {
    /// Crea el hilo del temporizador; `al_vencer` se ejecuta en él cada vez que vence y, si entra en
    /// pánico, `al_caer` recibe la causa (el hilo sigue vivo: quien llama decide dónde registrarla).
    ///
    /// # Errors
    ///
    /// El del sistema si no puede crear el hilo.
    pub fn iniciar(
        nombre: &str,
        al_vencer: impl Fn() + Send + 'static,
        al_caer: impl Fn(&str) + Send + 'static,
    ) -> std::io::Result<Self> {
        let compartido = Arc::new(Compartido {
            plan: Mutex::new(Plan {
                vence: None,
                parar: false,
            }),
            despertar: Condvar::new(),
        });
        let para_hilo = Arc::clone(&compartido);
        let hilo = std::thread::Builder::new()
            .name(nombre.to_string())
            .spawn(move || bucle(&para_hilo, &al_vencer, &al_caer))?;
        Ok(Self {
            compartido,
            hilo: Mutex::new(Some(hilo)),
        })
    }

    /// Arma (o re-arma, sustituyendo al armado anterior) para dentro de `espera`.
    ///
    /// Auditoría 09/12, M1-03: `Instant::now() + espera` entraba en pánico con una gracia absurda
    /// del `.env` (en el hilo principal, al arrancar). `espera` se recorta a
    /// [`crate::plazos::TOPE_DE_PLAZO`] y, si aun así no cabe, no se arma (equivale a «nunca»).
    pub fn armar(&self, espera: Duration) {
        bloquear(&self.compartido.plan).vence = instante_tras(Instant::now(), espera);
        self.compartido.despertar.notify_all();
    }

    /// Cancela lo armado. Devuelve si había algo armado.
    pub fn cancelar(&self) -> bool {
        let habia = bloquear(&self.compartido.plan).vence.take().is_some();
        self.compartido.despertar.notify_all();
        habia
    }

    /// ¿Hay un disparo pendiente?
    pub fn armado(&self) -> bool {
        bloquear(&self.compartido.plan).vence.is_some()
    }

    /// Detiene el hilo y espera a que termine (idempotente). Lo armado se descarta.
    pub fn detener(&self) {
        {
            let mut p = bloquear(&self.compartido.plan);
            p.parar = true;
            p.vence = None;
        }
        self.compartido.despertar.notify_all();
        if let Some(h) = bloquear(&self.hilo).take() {
            let _ = h.join();
        }
    }
}

/// Cuerpo del hilo: duerme hasta el vencimiento y ejecuta la acción protegida.
fn bucle(c: &Compartido, al_vencer: &dyn Fn(), al_caer: &dyn Fn(&str)) {
    let mut plan = bloquear(&c.plan);
    loop {
        if plan.parar {
            return;
        }
        match plan.vence {
            None => {
                plan = c
                    .despertar
                    .wait(plan)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
            Some(t) => {
                let ahora = Instant::now();
                if ahora >= t {
                    plan.vence = None;
                    drop(plan);
                    // Auditoría 09/12, M1-09: antes se descartaba la causa; solo quedaba el rastro del
                    // gancho de pánico, que no existe fuera del proceso del demonio.
                    if let Err(causa) = panico::capturar(al_vencer) {
                        al_caer(&causa);
                    }
                    plan = bloquear(&c.plan);
                } else {
                    plan = c
                        .despertar
                        .wait_timeout(plan, t - ahora)
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0;
                }
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{channel, Receiver};

    /// Tope de seguridad de las esperas POSITIVAS («debe haber vencido»): solo evita colgar la
    /// batería si el producto se rompe; el veredicto no depende de él. Antes cada espera era un
    /// `sleep` fijo de 100-200 ms y, con la máquina cargada, el hilo del temporizador no llegaba
    /// a ejecutar la acción a tiempo y la cuenta salía corta.
    const TOPE: Duration = Duration::from_secs(30);

    /// Temporizador cuya acción cuenta y avisa por un canal en cada vencimiento: la prueba espera
    /// la señal en lugar de dormir. `antes_de_avisar` corre entre contar y avisar (para el pánico).
    fn con_aviso(
        antes_de_avisar: impl Fn(usize) + Send + 'static,
    ) -> (Temporizador, Arc<AtomicUsize>, Receiver<usize>) {
        let cuenta = Arc::new(AtomicUsize::new(0));
        let (tx, rx) = channel();
        let c = Arc::clone(&cuenta);
        let t = Temporizador::iniciar(
            "prueba",
            move || {
                let n = c.fetch_add(1, Ordering::SeqCst) + 1;
                let _ = tx.send(n);
                antes_de_avisar(n);
            },
            |_| {},
        )
        .unwrap();
        (t, cuenta, rx)
    }

    #[test]
    fn vence_una_vez_y_se_puede_rearmar() {
        let (t, cuenta, rx) = con_aviso(|_| {});
        t.armar(Duration::from_millis(20));
        assert!(t.armado());
        assert_eq!(rx.recv_timeout(TOPE), Ok(1));
        // El plan se limpia ANTES de ejecutar la acción: tras la señal ya no está armado.
        assert!(!t.armado());
        t.armar(Duration::from_millis(20));
        assert_eq!(rx.recv_timeout(TOPE), Ok(2));
        assert_eq!(cuenta.load(Ordering::SeqCst), 2);
        t.detener();
    }

    #[test]
    fn cancelar_y_sustituir() {
        let (t, cuenta, rx) = con_aviso(|_| {});
        t.armar(Duration::from_millis(50));
        assert!(t.cancelar());
        assert!(!t.cancelar());
        // Espera NEGATIVA: dormir de más nunca da un falso fallo, solo da más margen al fallo real.
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(cuenta.load(Ordering::SeqCst), 0);
        // Armar sobre armado sustituye: solo vence la segunda fecha.
        t.armar(Duration::from_secs(60));
        t.armar(Duration::from_millis(20));
        assert_eq!(rx.recv_timeout(TOPE), Ok(1));
        assert_eq!(cuenta.load(Ordering::SeqCst), 1);
        t.detener();
    }

    #[test]
    fn un_panico_en_la_accion_no_mata_al_temporizador() {
        let (t, cuenta, rx) = con_aviso(|n| {
            if n == 1 {
                panic!("fallo de prueba");
            }
        });
        t.armar(Duration::from_millis(10));
        assert_eq!(rx.recv_timeout(TOPE), Ok(1));
        // Tras el pánico el hilo sigue vivo y vence la siguiente fecha.
        t.armar(Duration::from_millis(10));
        assert_eq!(rx.recv_timeout(TOPE), Ok(2));
        assert_eq!(cuenta.load(Ordering::SeqCst), 2);
        t.detener();
    }

    #[test]
    fn la_causa_del_panico_llega_a_al_caer() {
        let (tx, rx) = channel::<String>();
        let t = Temporizador::iniciar(
            "prueba-causa",
            || panic!("causa inducida"),
            move |causa| {
                let _ = tx.send(causa.to_string());
            },
        )
        .unwrap();
        t.armar(Duration::from_millis(10));
        assert_eq!(rx.recv_timeout(TOPE).as_deref(), Ok("causa inducida"));
        t.detener();
    }

    /// Auditoría 09/12, M1-03: una gracia absurda no desborda el `Instant` ni entra en pánico.
    #[test]
    fn armar_con_un_plazo_absurdo_no_entra_en_panico() {
        let (t, _cuenta, _rx) = con_aviso(|_| {});
        t.armar(Duration::MAX);
        assert!(t.armado());
        t.detener();
    }
}
