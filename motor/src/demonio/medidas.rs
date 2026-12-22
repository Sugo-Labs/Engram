//! Cola de las medidas de los turnos: el recall de sombra del canario se hace DESPUÉS de contestar
//! al hook, en un hilo propio, para que el usuario no espere a un registro que él no lee.
//!
//! Topes ([`TOPE_DE_MEDIDAS`] y [`TOPE_DE_BYTES`]): con la cola llena se descarta la medida NUEVA y
//! se cuenta; quien encarga nunca espera. Las medidas salen de una en una y en orden de llegada, así
//! que las líneas del registro conservan ese orden y el embebedor no recibe varias a la vez.
//!
//! HILO (uno, de papel fijo): dueño, [`ColaDeMedidas`]; lee solo esta cola; se para con
//! [`ColaDeMedidas::vaciar`], que deja de admitir, espera con tope a que acabe lo encolado y, si no
//! da tiempo, cuenta el resto como descartado y abandona el hilo (un cálculo del embebedor no se
//! interrumpe). El pánico de una medida se captura, se anota y se cuenta, y el hilo sigue. Si el hilo
//! muriese, la cola se llenaría y los descartes se verían en `engram verificar`.
//!
//! Cada medida guarda desde que se encola su marca de despacho en vuelo: la descarga de los modelos
//! se aplaza mientras quede alguna, sin un hueco entre el fin del turno y el inicio de la medida en
//! el que se descargarían para volver a cargarse, ya sin nadie que rearmara la descarga.
//!
//! Toda medida encargada acaba contada una sola vez: registrada, fallida o descartada.
//!
//! Puerta pública (del demonio): [`ColaDeMedidas`], [`Contadores`].

use super::estado::GuardaDespacho;
use super::eventos::canario_turno::MedidaDeTurno;
use crate::panico;
use crate::plazos::restante_hasta;
use crate::sincro::bloquear;
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

/// Medidas que esperan como mucho. A una mediana de 0,8 s por medida son unos 25 s de atraso: cubre
/// la carga del modelo en frío y una ráfaga de varias sesiones; más allá, un embebedor que no
/// avanza solo acumularía trabajo viejo.
const TOPE_DE_MEDIDAS: usize = 32;

/// Bytes de texto que esperan como mucho. El embebedor rechaza un texto de más de 1 MiB, así que uno
/// que no quepa aquí tampoco se podría medir.
const TOPE_DE_BYTES: usize = 4 * 1024 * 1024;

/// Recuento desde que arrancó el demonio.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Contadores {
    /// En la cola o en marcha.
    pub(super) pendientes: u64,
    /// Con su línea escrita.
    pub(super) registradas: u64,
    /// Sin medir: la cola estaba llena o el demonio se cerró antes.
    pub(super) descartadas: u64,
    /// Con un error o un pánico (la causa queda en el registro del demonio).
    pub(super) fallidas: u64,
}

/// «¿Puedo escribir mi línea?»: lo que una medida pregunta justo antes de escribirla.
type Permiso<'a> = &'a dyn Fn() -> bool;

struct Encargo {
    medida: MedidaDeTurno,
    /// Solo se conserva: al caer con el encargo deja de contar como despacho en vuelo.
    _despacho: GuardaDespacho,
}

/// En qué está el hilo.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Curso {
    EnReposo,
    Midiendo,
    /// Tiene permiso para escribir su línea: ya no se puede abandonar sin contarla dos veces.
    Escribiendo,
    /// El cierre no pudo esperarla y ya la contó como descartada: no debe escribir.
    Abandonada,
}

struct Cola {
    pendientes: VecDeque<Encargo>,
    bytes: usize,
    curso: Curso,
    cerrada: bool,
    registradas: u64,
    descartadas: u64,
    fallidas: u64,
}

impl Cola {
    fn acabada(&self) -> bool {
        self.pendientes.is_empty() && self.curso == Curso::EnReposo
    }
}

struct Compartido {
    cola: Mutex<Cola>,
    /// Suena al encolar, al cerrar y al acabar cada medida.
    aviso: Condvar,
    /// Dónde queda la causa de una medida fallida.
    al_fallar: Box<dyn Fn(&str) + Send + Sync>,
}

/// La cola y su hilo.
pub(super) struct ColaDeMedidas {
    compartido: Arc<Compartido>,
    hilo: Mutex<Option<JoinHandle<()>>>,
}

impl ColaDeMedidas {
    /// Crea el hilo. `medir` hace una medida y escribe su línea solo si el [`Permiso`] dice que sí;
    /// `al_fallar` recibe la causa de cada medida fallida.
    ///
    /// # Errors
    ///
    /// El del sistema si no puede crear el hilo.
    pub(super) fn iniciar(
        medir: impl Fn(&MedidaDeTurno, Permiso<'_>) -> Result<(), String> + Send + 'static,
        al_fallar: impl Fn(&str) + Send + Sync + 'static,
    ) -> std::io::Result<Self> {
        let compartido = Arc::new(Compartido {
            cola: Mutex::new(Cola {
                pendientes: VecDeque::new(),
                bytes: 0,
                curso: Curso::EnReposo,
                cerrada: false,
                registradas: 0,
                descartadas: 0,
                fallidas: 0,
            }),
            aviso: Condvar::new(),
            al_fallar: Box::new(al_fallar),
        });
        let para_hilo = Arc::clone(&compartido);
        let hilo = std::thread::Builder::new()
            .name("engram-demonio-medidas".to_string())
            .spawn(move || bucle(&para_hilo, medir))?;
        Ok(Self {
            compartido,
            hilo: Mutex::new(Some(hilo)),
        })
    }

    /// Encola una medida sin esperar nunca. Si no cabe, o el demonio ya se cierra, se descarta y se
    /// cuenta; un texto que no cabría ni con la cola vacía no es un descarte sino una medida fallida.
    pub(super) fn encolar(&self, medida: MedidaDeTurno, despacho: GuardaDespacho) {
        let bytes = medida.prompt.len();
        let mut cola = bloquear(&self.compartido.cola);
        if bytes > TOPE_DE_BYTES {
            cola.fallidas += 1;
            drop(cola);
            (self.compartido.al_fallar)(&format!(
                "el mensaje ocupa {bytes} bytes y no se puede medir"
            ));
            return;
        }
        if cola.cerrada
            || cola.pendientes.len() >= TOPE_DE_MEDIDAS
            || cola.bytes + bytes > TOPE_DE_BYTES
        {
            cola.descartadas += 1;
            return;
        }
        cola.bytes += bytes;
        cola.pendientes.push_back(Encargo {
            medida,
            _despacho: despacho,
        });
        drop(cola);
        self.compartido.aviso.notify_all();
    }

    /// Los contadores de ahora mismo.
    pub(super) fn contadores(&self) -> Contadores {
        let cola = bloquear(&self.compartido.cola);
        let en_marcha = matches!(cola.curso, Curso::Midiendo | Curso::Escribiendo);
        Contadores {
            pendientes: cola.pendientes.len() as u64 + u64::from(en_marcha),
            registradas: cola.registradas,
            descartadas: cola.descartadas,
            fallidas: cola.fallidas,
        }
    }

    /// Deja de admitir medidas y espera hasta `limite` a que acaben las que hay. Las que no dan
    /// tiempo, incluida la que esté en marcha, se cuentan como descartadas; devuelve cuántas fueron.
    pub(super) fn vaciar(&self, limite: Instant) -> u64 {
        let c = &self.compartido;
        let mut cola = bloquear(&c.cola);
        cola.cerrada = true;
        c.aviso.notify_all();
        while !cola.acabada() {
            let queda = restante_hasta(limite);
            if queda.is_zero() {
                break;
            }
            cola = c
                .aviso
                .wait_timeout(cola, queda)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        let acabada = cola.acabada();
        let mut sin_medir = cola.pendientes.len() as u64;
        cola.pendientes.clear();
        cola.bytes = 0;
        if cola.curso == Curso::Midiendo {
            cola.curso = Curso::Abandonada;
            sin_medir += 1;
        }
        cola.descartadas += sin_medir;
        drop(cola);
        if let Some(h) = bloquear(&self.hilo).take() {
            // Sin nada en marcha el hilo solo tiene que salir de su bucle; si no, se abandona.
            if acabada {
                let _ = h.join();
            }
        }
        sin_medir
    }
}

/// Cuerpo del hilo: una medida detrás de otra hasta que la cola se cierra y se queda vacía.
fn bucle(c: &Compartido, medir: impl Fn(&MedidaDeTurno, Permiso<'_>) -> Result<(), String>) {
    while let Some(encargo) = siguiente(c) {
        let resultado = panico::capturar(|| medir(&encargo.medida, &|| reclamar(c)))
            .unwrap_or_else(|causa| Err(format!("pánico: {causa}")));
        if let Err(causa) = &resultado {
            // La abandonada ya está contada y su fallo es solo que el almacén se cerró.
            if bloquear(&c.cola).curso != Curso::Abandonada {
                (c.al_fallar)(causa);
            }
        }
        acabar(c, resultado.is_ok());
    }
}

/// Espera (sin tope: es el reposo del hilo) la siguiente medida; `None` al cerrarse la cola vacía.
fn siguiente(c: &Compartido) -> Option<Encargo> {
    let mut cola = bloquear(&c.cola);
    loop {
        if let Some(encargo) = cola.pendientes.pop_front() {
            cola.bytes -= encargo.medida.prompt.len();
            cola.curso = Curso::Midiendo;
            return Some(encargo);
        }
        if cola.cerrada {
            return None;
        }
        cola = c.aviso.wait(cola).unwrap_or_else(PoisonError::into_inner);
    }
}

/// ¿Puede la medida en marcha escribir su línea? No, si el cierre ya la dio por descartada.
fn reclamar(c: &Compartido) -> bool {
    let mut cola = bloquear(&c.cola);
    if cola.curso == Curso::Abandonada {
        return false;
    }
    cola.curso = Curso::Escribiendo;
    true
}

fn acabar(c: &Compartido, registrada: bool) {
    let mut cola = bloquear(&c.cola);
    if cola.curso != Curso::Abandonada {
        if registrada {
            cola.registradas += 1;
        } else {
            cola.fallidas += 1;
        }
    }
    cola.curso = Curso::EnReposo;
    drop(cola);
    c.aviso.notify_all();
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::plazos::limite_tras;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::time::Duration;

    /// Tope de seguridad de las esperas positivas: solo evita colgar la batería.
    const TOPE: Duration = Duration::from_secs(30);

    fn medida(prompt: impl Into<String>) -> MedidaDeTurno {
        MedidaDeTurno {
            prompt: prompt.into(),
            ahora: 0,
        }
    }

    /// Una cola cuya medida avisa de que empieza (`empezadas`), espera un permiso (`seguir`) y, si
    /// la dejan escribir, apunta su texto en `escritas`.
    struct Banco {
        cola: ColaDeMedidas,
        empezadas: Receiver<String>,
        seguir: Sender<()>,
        escritas: Arc<Mutex<Vec<String>>>,
        causas: Arc<Mutex<Vec<String>>>,
        en_vuelo: Arc<AtomicUsize>,
    }

    impl Banco {
        fn nuevo() -> Self {
            let (aviso, empezadas) = channel();
            let (seguir, permiso) = channel();
            let escritas = Arc::new(Mutex::new(Vec::new()));
            let causas = Arc::new(Mutex::new(Vec::new()));
            let (e, c) = (Arc::clone(&escritas), Arc::clone(&causas));
            let cola = ColaDeMedidas::iniciar(
                move |m, puede_escribir| {
                    let _ = aviso.send(m.prompt.clone());
                    let _ = permiso.recv();
                    match m.prompt.as_str() {
                        "pánico" => std::panic::resume_unwind(Box::new("inducido")),
                        "error" => return Err("sin embebedor".to_string()),
                        _ => {}
                    }
                    if puede_escribir() {
                        bloquear(&e).push(m.prompt.clone());
                    }
                    Ok(())
                },
                move |causa| bloquear(&c).push(causa.to_string()),
            )
            .unwrap();
            Self {
                cola,
                empezadas,
                seguir,
                escritas,
                causas,
                en_vuelo: Arc::new(AtomicUsize::new(0)),
            }
        }

        fn encolar(&self, prompt: impl Into<String>) {
            self.cola
                .encolar(medida(prompt), GuardaDespacho::nueva(&self.en_vuelo));
        }

        /// Encola `prompt` y espera a que el hilo la tenga en marcha (bloqueada en su permiso).
        fn ocupar(&self, prompt: &str) {
            self.encolar(prompt);
            assert_eq!(self.empezadas.recv_timeout(TOPE).as_deref(), Ok(prompt));
        }

        fn permitir(&self, cuantas: usize) {
            for _ in 0..cuantas {
                self.seguir.send(()).unwrap();
            }
        }

        fn vaciar(&self, tope: Duration) -> u64 {
            self.cola.vaciar(limite_tras(Instant::now(), tope))
        }

        fn escritas(&self) -> Vec<String> {
            bloquear(&self.escritas).clone()
        }
    }

    #[test]
    fn llena_descarta_lo_nuevo_lo_cuenta_y_conserva_el_orden() {
        let b = Banco::nuevo();
        b.ocupar("en marcha");
        for i in 0..TOPE_DE_MEDIDAS + 5 {
            b.encolar(format!("m{i}"));
        }
        assert_eq!(
            b.cola.contadores(),
            Contadores {
                pendientes: TOPE_DE_MEDIDAS as u64 + 1,
                descartadas: 5,
                ..Contadores::default()
            }
        );
        // Lo descartado no retiene la descarga de los modelos; lo pendiente, sí.
        assert_eq!(b.en_vuelo.load(Ordering::SeqCst), TOPE_DE_MEDIDAS + 1);
        b.permitir(TOPE_DE_MEDIDAS + 1);
        assert_eq!(b.vaciar(TOPE), 0);
        let mut esperadas = vec!["en marcha".to_string()];
        esperadas.extend((0..TOPE_DE_MEDIDAS).map(|i| format!("m{i}")));
        assert_eq!(b.escritas(), esperadas);
        assert_eq!(
            b.cola.contadores(),
            Contadores {
                registradas: TOPE_DE_MEDIDAS as u64 + 1,
                descartadas: 5,
                ..Contadores::default()
            }
        );
        assert_eq!(b.en_vuelo.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn los_bytes_tambien_llenan_la_cola_y_se_liberan_al_salir() {
        let b = Banco::nuevo();
        b.ocupar("en marcha");
        let mitad = "x".repeat(TOPE_DE_BYTES / 2);
        b.encolar(mitad.clone());
        b.encolar(mitad.clone());
        b.encolar("una más");
        assert_eq!(b.cola.contadores().descartadas, 1);
        b.permitir(2);
        assert_eq!(b.empezadas.recv_timeout(TOPE).as_deref(), Ok(&*mitad));
        assert_eq!(b.empezadas.recv_timeout(TOPE).as_deref(), Ok(&*mitad));
        b.encolar(mitad.clone());
        assert_eq!(b.cola.contadores().descartadas, 1, "ya hay sitio");
        // Uno que no cabe ni con la cola vacía no es un descarte: no se podría medir nunca.
        b.encolar("x".repeat(TOPE_DE_BYTES + 1));
        let c = b.cola.contadores();
        assert_eq!((c.descartadas, c.fallidas), (1, 1));
        assert!(bloquear(&b.causas)[0].contains("no se puede medir"));
        b.permitir(2);
        assert_eq!(b.vaciar(TOPE), 0);
    }

    #[test]
    fn un_error_o_un_panico_se_anotan_se_cuentan_y_no_paran_el_hilo() {
        let b = Banco::nuevo();
        for t in ["pánico", "error", "buena"] {
            b.encolar(t);
        }
        b.permitir(3);
        assert_eq!(b.vaciar(TOPE), 0);
        assert_eq!(b.escritas(), ["buena"]);
        assert_eq!(*bloquear(&b.causas), ["pánico: inducido", "sin embebedor"]);
        assert_eq!(
            b.cola.contadores(),
            Contadores {
                registradas: 1,
                fallidas: 2,
                ..Contadores::default()
            }
        );
        assert_eq!(b.en_vuelo.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn el_cierre_abandona_una_medida_atascada_en_su_tope_y_no_la_cuenta_dos_veces() {
        let b = Banco::nuevo();
        b.ocupar("atascada");
        b.encolar("pendiente");
        let inicio = Instant::now();
        assert_eq!(b.vaciar(Duration::from_millis(100)), 2);
        assert!(inicio.elapsed() < Duration::from_secs(5), "tiene tope");
        b.encolar("llega tarde");
        let cuenta = Contadores {
            descartadas: 3,
            ..Contadores::default()
        };
        assert_eq!(b.cola.contadores(), cuenta);
        // Al desatascarse no escribe: su turno ya consta como descartado.
        b.permitir(1);
        let limite = limite_tras(Instant::now(), TOPE);
        while b.en_vuelo.load(Ordering::SeqCst) > 0 && Instant::now() < limite {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(b.en_vuelo.load(Ordering::SeqCst), 0);
        assert!(b.escritas().is_empty());
        assert_eq!(b.cola.contadores(), cuenta);
    }

    #[test]
    fn con_varios_hilos_encolando_ninguna_se_pierde_ni_se_repite() {
        const HILOS: usize = 8;
        const POR_HILO: usize = 200;
        let b = Banco::nuevo();
        b.permitir(HILOS * POR_HILO);
        std::thread::scope(|s| {
            for h in 0..HILOS {
                let (cola, en_vuelo) = (&b.cola, &b.en_vuelo);
                s.spawn(move || {
                    for i in 0..POR_HILO {
                        cola.encolar(medida(format!("{h}-{i}")), GuardaDespacho::nueva(en_vuelo));
                        if i % 16 == 0 {
                            std::thread::yield_now();
                        }
                    }
                });
            }
        });
        assert_eq!(b.vaciar(TOPE), 0);
        let c = b.cola.contadores();
        assert_eq!(
            c.registradas + c.descartadas,
            (HILOS * POR_HILO) as u64,
            "{c:?}"
        );
        let mut escritas = b.escritas();
        assert_eq!(escritas.len() as u64, c.registradas);
        // Dentro de cada hilo se conserva el orden de llegada.
        for h in 0..HILOS {
            let prefijo = format!("{h}-");
            let suyas: Vec<usize> = escritas
                .iter()
                .filter_map(|t| t.strip_prefix(&prefijo)?.parse().ok())
                .collect();
            assert!(suyas.windows(2).all(|p| p[0] < p[1]), "{suyas:?}");
        }
        escritas.sort();
        escritas.dedup();
        assert_eq!(escritas.len() as u64, c.registradas, "sin repetidas");
    }
}
