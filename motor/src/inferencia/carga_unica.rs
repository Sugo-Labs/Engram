//! Carga perezosa ÚNICA de un modelo, compartida entre hilos: el porte de `memoizeInFlight`
//! (`src/device.js`), dueño único del patrón para el embebedor y el reranker.
//!
//! Reglas heredadas de Node, con su porqué:
//!
//! - N peticiones simultáneas con el modelo frío comparten UNA sola carga. Un guarda ingenuo
//!   («si no está cargado, cargo») deja pasar a todas mientras dura la primera carga; en Node eso
//!   cargó N copias del mismo GGUF (incidente del reranker: el gemelo del embebedor que nunca se
//!   parcheó). Por eso el patrón vive en UN sitio y los dos modelos lo piden.
//! - Un fallo NO queda memorizado: todas las que esperaban ESA carga reciben su mismo error y la
//!   siguiente petición vuelve a intentarlo (un fallo transitorio no deja el proceso muerto para
//!   siempre).
//! - Liberar (la descarga por inactividad del demonio) olvida el modelo cargado SIN esperar a
//!   nada: si hay una carga en curso no la toca, y esa carga deja el modelo listo al terminar
//!   (en Node el cargador en vuelo asignaba sus globales después del `dispose`). Un cálculo en
//!   curso conserva su `Arc` y termina con seguridad; la memoria se libera al soltarlo.
//!
//! Lo que añade Rust:
//!
//! - La carga corre FUERA del cerrojo: liberar, preguntar si está cargado o esperar no se
//!   bloquean detrás de un fichero de 600 MB.
//! - Quien espera la carga de otro lo hace con tope ([`ErrorModelo::CargaSinTerminar`]): toda
//!   espera tiene tiempo límite.
//! - Si el cargador entra en pánico, una guarda devuelve la ranura a «vacía» y despierta a los
//!   que esperaban, que reintentan: el pánico no envenena el estado.
//!
//! Puerta pública: [`CargaUnica`], [`Obtenido`], [`AvisoDeCarga`], [`ESPERA_DE_CARGA`].

use crate::error::ErrorModelo;
use crate::plazos::limite_tras;
use crate::sincro::bloquear;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Lo más que una petición espera a la carga de un modelo que hace OTRA (120 s). Una carga normal
/// dura unos segundos (leer 600 MB y, con GPU, subir los pesos); el tope solo existe para que un
/// disco colgado no retenga para siempre a todas las peticiones que llegan detrás.
pub const ESPERA_DE_CARGA: Duration = Duration::from_secs(120);

/// Quien deja constancia de una carga terminada (el registro del demonio): recibe la línea ya
/// compuesta por el proveedor del modelo. La biblioteca no escribe en ningún registro por su cuenta.
pub type AvisoDeCarga = Arc<dyn Fn(&str) + Send + Sync>;

/// En qué punto está la ranura.
enum Fase<T> {
    /// Sin modelo y sin carga en curso.
    Vacia,
    /// Una petición está cargando; `turno` identifica ESA carga.
    Cargando { turno: u64 },
    /// Modelo en memoria.
    Lista(Arc<T>),
}

struct Ranura<T, E> {
    fase: Fase<T>,
    /// Contador de cargas iniciadas: distingue una carga de la siguiente.
    turno: u64,
    /// Error de la última carga fallida y su turno: lo recogen los que esperaban esa carga.
    fallo: Option<(u64, E)>,
}

/// El modelo pedido y, si esta llamada fue la que lo cargó, cuánto tardó.
pub struct Obtenido<T> {
    /// El modelo, compartido.
    pub modelo: Arc<T>,
    /// `Some` solo en la llamada que hizo la carga (para dejar constancia en un registro).
    pub carga: Option<Duration>,
}

/// Ranura de un modelo con carga perezosa única (ver la cabecera del módulo).
pub struct CargaUnica<T, E> {
    ranura: Mutex<Ranura<T, E>>,
    cambio: Condvar,
    espera_maxima: Duration,
}

/// Devuelve la ranura a «vacía» si el cargador no llegó a publicar su resultado (pánico).
struct Guarda<'a, T, E> {
    carga: &'a CargaUnica<T, E>,
    turno: u64,
    armada: bool,
}

impl<T, E> Drop for Guarda<'_, T, E> {
    fn drop(&mut self) {
        if !self.armada {
            return;
        }
        let mut r = bloquear(&self.carga.ranura);
        if matches!(r.fase, Fase::Cargando { turno } if turno == self.turno) {
            r.fase = Fase::Vacia;
        }
        drop(r);
        self.carga.cambio.notify_all();
    }
}

impl<T, E: Clone + From<ErrorModelo>> CargaUnica<T, E> {
    /// Ranura vacía. `espera_maxima` es lo más que espera una petición a la carga que hace OTRA;
    /// el límite lo arma [`crate::plazos::limite_tras`], que la recorta a su techo, porque
    /// `Instant + Duration` entra en pánico al desbordar (un solo techo para todos los plazos).
    pub fn nueva(espera_maxima: Duration) -> Self {
        CargaUnica {
            ranura: Mutex::new(Ranura {
                fase: Fase::Vacia,
                turno: 0,
                fallo: None,
            }),
            cambio: Condvar::new(),
            espera_maxima,
        }
    }

    /// El modelo cargado, cargándolo con `cargar` si hace falta (y si nadie lo está cargando ya).
    ///
    /// # Errors
    /// El de `cargar` (de esta llamada o de la carga ajena que se esperaba), o
    /// [`ErrorModelo::CargaSinTerminar`] si la carga ajena excede la espera máxima.
    pub fn obtener(&self, cargar: impl FnOnce() -> Result<T, E>) -> Result<Obtenido<T>, E> {
        let limite = limite_tras(Instant::now(), self.espera_maxima);
        let mut r = bloquear(&self.ranura);
        // Carga ajena que se está esperando (su turno), si la hay.
        let mut esperada: Option<u64> = None;
        loop {
            match &r.fase {
                Fase::Lista(m) => {
                    return Ok(Obtenido {
                        modelo: Arc::clone(m),
                        carga: None,
                    })
                }
                Fase::Vacia => {
                    if let Some((turno, e)) = &r.fallo {
                        if esperada == Some(*turno) {
                            return Err(e.clone());
                        }
                    }
                    r.turno = r.turno.wrapping_add(1);
                    let turno = r.turno;
                    r.fase = Fase::Cargando { turno };
                    drop(r);
                    return self.cargar_turno(turno, cargar);
                }
                Fase::Cargando { turno } => {
                    esperada = Some(*turno);
                    let restante = limite.saturating_duration_since(Instant::now());
                    if restante.is_zero() {
                        return Err(ErrorModelo::CargaSinTerminar {
                            segundos: self.espera_maxima.as_secs(),
                        }
                        .into());
                    }
                    r = self.esperar(r, restante);
                }
            }
        }
    }

    /// [`CargaUnica::obtener`] más la constancia de la carga: si esta llamada fue la que cargó el
    /// modelo y hay `aviso`, le entrega la línea que compone `linea(modelo, tiempo_de_carga)`.
    ///
    /// Único dueño del «obtener y avisar»: el proveedor del embebedor y el del reranker lo
    /// escribían igual salvo por el texto, y un cambio de regla (por ejemplo, avisar también de
    /// las recargas) tenía que acordarse en los dos.
    ///
    /// # Errors
    /// Los de [`CargaUnica::obtener`].
    pub fn obtener_con_aviso(
        &self,
        cargar: impl FnOnce() -> Result<T, E>,
        aviso: Option<&AvisoDeCarga>,
        linea: impl FnOnce(&T, Duration) -> String,
    ) -> Result<Arc<T>, E> {
        let o = self.obtener(cargar)?;
        if let (Some(tardo), Some(aviso)) = (o.carga, aviso) {
            aviso(&linea(&o.modelo, tardo));
        }
        Ok(o.modelo)
    }

    /// Ejecuta la carga del `turno` fuera del cerrojo y publica el resultado.
    fn cargar_turno(
        &self,
        turno: u64,
        cargar: impl FnOnce() -> Result<T, E>,
    ) -> Result<Obtenido<T>, E> {
        let mut guarda = Guarda {
            carga: self,
            turno,
            armada: true,
        };
        let inicio = Instant::now();
        let resultado = cargar();
        let tardo = inicio.elapsed();
        guarda.armada = false;
        let mut r = bloquear(&self.ranura);
        let sigue_siendo_mia = matches!(r.fase, Fase::Cargando { turno: t } if t == turno);
        let salida = match resultado {
            Ok(modelo) => {
                let modelo = Arc::new(modelo);
                if sigue_siendo_mia {
                    r.fase = Fase::Lista(Arc::clone(&modelo));
                }
                Ok(Obtenido {
                    modelo,
                    carga: Some(tardo),
                })
            }
            Err(e) => {
                if sigue_siendo_mia {
                    r.fase = Fase::Vacia;
                }
                r.fallo = Some((turno, e.clone()));
                Err(e)
            }
        };
        drop(r);
        self.cambio.notify_all();
        salida
    }

    fn esperar<'a>(
        &'a self,
        r: MutexGuard<'a, Ranura<T, E>>,
        tope: Duration,
    ) -> MutexGuard<'a, Ranura<T, E>> {
        self.cambio
            .wait_timeout(r, tope)
            .map_or_else(|e| e.into_inner().0, |(g, _)| g)
    }

    /// El modelo en memoria ahora mismo, sin cargarlo ni esperar a una carga en curso: para quien
    /// solo quiere LEER su estado (`admin.status`) y no debe provocar 650 MB de carga por mirar.
    pub fn cargado(&self) -> Option<Arc<T>> {
        match &bloquear(&self.ranura).fase {
            Fase::Lista(m) => Some(Arc::clone(m)),
            _ => None,
        }
    }

    /// ¿Hay un modelo en memoria ahora mismo? (No cuenta una carga en curso.)
    pub fn lista(&self) -> bool {
        matches!(bloquear(&self.ranura).fase, Fase::Lista(_))
    }

    /// Olvida el modelo cargado sin esperar a nada (ver la cabecera). Devuelve si había uno.
    /// El modelo se libera cuando lo suelte el último cálculo que lo esté usando.
    pub fn liberar(&self) -> bool {
        let soltado = {
            let mut r = bloquear(&self.ranura);
            match std::mem::replace(&mut r.fase, Fase::Vacia) {
                Fase::Lista(m) => Some(m),
                otra @ Fase::Cargando { .. } => {
                    r.fase = otra;
                    None
                }
                Fase::Vacia => None,
            }
        };
        // Se suelta FUERA del cerrojo: liberar cientos de MB no debe retener a nadie.
        soltado.is_some()
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::error::ErrorEmbeddings;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Barrier;

    type Ranura = CargaUnica<u32, ErrorEmbeddings>;

    fn fallo(detalle: &str) -> ErrorEmbeddings {
        ErrorModelo::opcion_invalida(detalle).into()
    }

    #[test]
    fn el_aviso_solo_lo_da_la_llamada_que_cargo() {
        let c = Ranura::nueva(Duration::from_secs(30));
        let lineas = Mutex::new(Vec::new());
        let aviso: AvisoDeCarga = Arc::new(|_| {});
        let linea = |m: &u32, _: Duration| {
            lineas.lock().unwrap().push(*m);
            format!("cargado {m}")
        };
        let m = c.obtener_con_aviso(|| Ok(7), Some(&aviso), linea).unwrap();
        assert_eq!(*m, 7);
        // Ya cargado: no hay carga que anunciar y la línea ni se compone.
        c.obtener_con_aviso(|| Ok(9), Some(&aviso), linea).unwrap();
        assert_eq!(*lineas.lock().unwrap(), vec![7]);
        // Sin quien deje constancia no se compone nada.
        let otra = Ranura::nueva(Duration::from_secs(30));
        otra.obtener_con_aviso(|| Ok(1), None, linea).unwrap();
        assert_eq!(*lineas.lock().unwrap(), vec![7]);
    }

    #[test]
    fn varias_peticiones_simultaneas_comparten_una_sola_carga() {
        let c = Arc::new(Ranura::nueva(Duration::from_secs(30)));
        let cargas = Arc::new(AtomicUsize::new(0));
        let salida = Arc::new(Barrier::new(9));
        let hilos: Vec<_> = (0..8)
            .map(|_| {
                let (c, cargas, salida) =
                    (Arc::clone(&c), Arc::clone(&cargas), Arc::clone(&salida));
                std::thread::spawn(move || {
                    salida.wait();
                    c.obtener(|| {
                        cargas.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(150));
                        Ok(7)
                    })
                    .map(|o| (*o.modelo, o.carga.is_some()))
                })
            })
            .collect();
        salida.wait();
        let r: Vec<_> = hilos
            .into_iter()
            .map(|h| h.join().unwrap().unwrap())
            .collect();
        assert_eq!(cargas.load(Ordering::SeqCst), 1);
        assert!(r.iter().all(|(v, _)| *v == 7));
        // Solo UNA llamada se apunta la carga.
        assert_eq!(r.iter().filter(|(_, cargo)| *cargo).count(), 1);
        assert!(c.lista());
    }

    #[test]
    fn un_fallo_llega_a_todos_los_que_esperaban_y_no_queda_memorizado() {
        let c = Arc::new(Ranura::nueva(Duration::from_secs(30)));
        let cargas = Arc::new(AtomicUsize::new(0));
        let salida = Arc::new(Barrier::new(5));
        // Causa de la fragilidad: el cargador esperaba 150 ms fijos «a que lleguen los demás»; un
        // hilo que llegase tarde (máquina cargada) encontraba la carga ya fallada y no memorizada,
        // y abría una segunda (cargas == 2). Ahora el cargador no falla hasta que los 4 hilos han
        // entrado en `obtener`; la espera corta que queda solo cubre el instante entre apuntarse y
        // estar dentro.
        let entradas = Arc::new(AtomicUsize::new(0));
        let hilos: Vec<_> = (0..4)
            .map(|_| {
                let (c, cargas, salida, entradas) = (
                    Arc::clone(&c),
                    Arc::clone(&cargas),
                    Arc::clone(&salida),
                    Arc::clone(&entradas),
                );
                std::thread::spawn(move || {
                    salida.wait();
                    entradas.fetch_add(1, Ordering::SeqCst);
                    c.obtener(|| {
                        cargas.fetch_add(1, Ordering::SeqCst);
                        let limite = Instant::now() + Duration::from_secs(30);
                        while entradas.load(Ordering::SeqCst) < 4 && Instant::now() < limite {
                            std::thread::yield_now();
                        }
                        std::thread::sleep(Duration::from_millis(150));
                        Err(fallo("disco"))
                    })
                    .err()
                })
            })
            .collect();
        salida.wait();
        for h in hilos {
            assert_eq!(h.join().unwrap(), Some(fallo("disco")));
        }
        assert_eq!(cargas.load(Ordering::SeqCst), 1);
        assert!(!c.lista());
        // La siguiente petición reintenta de verdad y puede cargar.
        let o = c.obtener(|| Ok(9)).unwrap();
        assert_eq!((*o.modelo, o.carga.is_some()), (9, true));
        let o = c.obtener(|| Err(fallo("no debe cargar otra vez"))).unwrap();
        assert_eq!((*o.modelo, o.carga.is_none()), (9, true));
    }

    #[test]
    fn liberar_no_espera_a_la_carga_en_curso_y_la_carga_queda_lista() {
        let c = Arc::new(Ranura::nueva(Duration::from_secs(30)));
        let empezo = Arc::new(Barrier::new(2));
        let seguir = Arc::new(Barrier::new(2));
        let hilo = {
            let (c, empezo, seguir) = (Arc::clone(&c), Arc::clone(&empezo), Arc::clone(&seguir));
            std::thread::spawn(move || {
                c.obtener(|| {
                    empezo.wait();
                    seguir.wait();
                    Ok(3)
                })
                .map(|o| *o.modelo)
            })
        };
        empezo.wait();
        // Con la carga parada a medias: liberar vuelve sin esperarla y no suelta nada. Se lanza en
        // otro hilo y se espera su resultado por un canal: si liberar esperase a la carga, esta
        // no puede avanzar hasta `seguir` y el resultado no llegaría nunca; no hace falta una
        // cota de milisegundos (que con la máquina cargada decidía la prueba), solo un tope de
        // seguridad para no colgar la batería si el producto se rompe.
        let (tx, rx) = std::sync::mpsc::channel();
        let liberador = {
            let c = Arc::clone(&c);
            std::thread::spawn(move || {
                let soltado = c.liberar();
                let _ = tx.send((soltado, c.lista()));
            })
        };
        let (soltado, lista) = rx
            .recv_timeout(Duration::from_secs(30))
            .expect("liberar no debe esperar a la carga en curso");
        assert!(!soltado);
        assert!(!lista);
        liberador.join().unwrap();
        seguir.wait();
        assert_eq!(hilo.join().unwrap().unwrap(), 3);
        // Como en Node: la carga en vuelo deja el modelo listo; liberar ahora sí lo suelta.
        assert!(c.lista());
        assert!(c.liberar());
        assert!(!c.lista() && !c.liberar());
        let o = c.obtener(|| Ok(4)).unwrap();
        assert_eq!(*o.modelo, 4, "tras liberar se recarga de verdad");
    }

    #[test]
    fn quien_espera_una_carga_ajena_tiene_tope() {
        let c = Arc::new(Ranura::nueva(Duration::from_millis(80)));
        let empezo = Arc::new(Barrier::new(2));
        let seguir = Arc::new(Barrier::new(2));
        let hilo = {
            let (c, empezo, seguir) = (Arc::clone(&c), Arc::clone(&empezo), Arc::clone(&seguir));
            std::thread::spawn(move || {
                c.obtener(|| {
                    empezo.wait();
                    seguir.wait();
                    Ok(1)
                })
                .is_ok()
            })
        };
        empezo.wait();
        let e = c.obtener(|| Ok(2)).err().unwrap();
        assert_eq!(
            e,
            ErrorEmbeddings::Modelo(ErrorModelo::CargaSinTerminar { segundos: 0 })
        );
        seguir.wait();
        assert!(hilo.join().unwrap());
    }

    #[test]
    fn un_panico_del_cargador_no_envenena_la_ranura() {
        let c = Arc::new(Ranura::nueva(Duration::from_secs(30)));
        let c2 = Arc::clone(&c);
        let r = std::thread::spawn(move || {
            let _ = c2.obtener(|| -> Result<u32, ErrorEmbeddings> { panic!("cargador roto") });
        })
        .join();
        assert!(r.is_err());
        assert!(!c.lista());
        assert_eq!(*c.obtener(|| Ok(5)).unwrap().modelo, 5);
    }
}
