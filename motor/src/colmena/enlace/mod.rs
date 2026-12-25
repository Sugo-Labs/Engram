//! El ENLACE de la Colmena: el hilo que une el núcleo puro del nodo
//! ([`NucleoNodo`](crate::colmena::nodo::NucleoNodo)) con el bróker real por WebSocket (5.2 de la
//! especificación del relé).
//!
//! Es dueño del SOCKET, del HILO y de los relojes reales, y de nada más: no decide nada del
//! protocolo (eso es del núcleo), no calcula plazos (se los pide al núcleo con
//! `proximo_vencimiento`), ni el backoff (es de [`Reconexion`]), ni cuándo renovar el carnet (es de
//! `CarnetVigente`); sí decide cada cuánto se vuelca el tráfico contado. Traduce tramas a entradas del núcleo, ejecuta sus salidas en orden y entrega al
//! anfitrión (quien lo aloja: el demonio) lo que es del almacén como DATOS, por
//! [`AnfitrionDelEnlace`]: el enlace no abre la base.
//!
//! # Hilos y cómo se despierta
//!
//! Un solo hilo, `colmena`, dueño del `WebSocket` (de un solo dueño y un solo hilo), del núcleo,
//! de la reconexión, del carnet y del verificador de pares; nadie más los toca. Las órdenes locales
//! (preguntar, avalar, parar) entran por una cola ACOTADA (`sync_channel`, 64; llena = la orden se
//! rechaza en el acto y se cuenta). Cada respuesta vuelve por su propio canal de capacidad 1.
//!
//! Con socket abierto el hilo duerme en `WebSocket::leer(limite)`, que espera en `poll` del
//! sistema (no consume CPU) hasta lo primero entre «llega una trama» y `limite`, con
//! `limite = min(ahora + TICK, próximo vencimiento del núcleo, temporizadores de la reconexión)`.
//! `red::espera` no puede despertar una espera de socket desde otra cola, así que `TICK` (20 ms)
//! es la latencia máxima con que se atiende una orden mientras se lee: el hilo nunca queda sordo
//! más de eso, y despertarse 50 veces por segundo para mirar una cola vacía cuesta microsegundos
//! (no es espera activa: entre vuelta y vuelta el hilo está bloqueado en el sistema). Sin socket
//! duerme en la propia cola (`recv_timeout`) hasta el siguiente temporizador: una orden lo
//! despierta en el acto.
//!
//! # Apagado y fallos
//!
//! [`Enlace::parar`] marca una bandera atómica y deja `Parar` en la cola (si está llena, la
//! bandera basta: se mira en cada vuelta); el hilo pide `Detener` a la reconexión, cierra el
//! WebSocket con 1001 esperando el cierre del bróker [`ConfigDelEnlace::plazo_de_cierre`] como
//! mucho y termina. Quien para espera el aviso de fin con plazo y nunca se cuelga. Las esperas
//! que no se pueden interrumpir son las de la red, y todas tienen plazo (conectar, apretón del
//! WebSocket, escritura y HTTP del panel): el peor caso del apagado es su suma, configurable.
//!
//! Un pánico que escape en el hilo se captura en su cima: el estado pasa a `caido` con el motivo
//! (lo ve `admin.status`), los canales de respuesta se sueltan (quien espera una respuesta recibe
//! [`FalloDeRespuesta::SinEnlace`]) y el aviso de fin se da igual. El componente roto no se
//! reutiliza; el recall local sigue sin Colmena.
//!
//! Puerta pública: [`Enlace`], [`ConfigDelEnlace`], [`PiezasDelEnlace`], [`AnfitrionDelEnlace`],
//! [`PeticionDePregunta`], [`RespuestaEnCurso`], [`FalloDeRespuesta`], [`EstadoDelEnlace`],
//! [`ContadoresDelEnlace`] y [`ErrorDelEnlace`].

#![warn(clippy::wildcard_enum_match_arm)]

mod credencial;
mod hilo;
mod tiempo;

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use self::credencial::tenant_del_carnet;
use crate::almacen::trafico::Apunte;
use crate::colmena::carnet::{EstadoDelCarnet, RenovadorDeCarnet};
use crate::colmena::emparejar::SparkCompartido;
use crate::colmena::identidad::Identidad;
use crate::colmena::inyeccion::Reloj;
use crate::colmena::nodo::{ConfigDelNodo, InstantaneaDelNodo, OrdenDeRegistro, ResultadoDelAval};
use crate::colmena::pares::OrigenDeJwks;
use crate::colmena::protocolo::TOPE_MENSAJE_DEL_ENLACE;
use crate::colmena::reconexion::{ConfigReconexion, EstadoDelSupervisor, Reconexion};
use crate::colmena::seccion::ResultadoDelAsker;
use crate::json::{objeto, Valor};
use crate::red::websocket::OpcionesWs;
use crate::red::{Esquema, Plazos, Url};
use crate::sincro::bloquear;

/// Órdenes locales que caben en la cola del hilo (5.2).
pub const CAPACIDAD_DE_LA_COLA: usize = 64;

/// Quien aloja el enlace: lo que el enlace pide al almacén y al registro, como datos. Se mueve al
/// hilo de la Colmena y solo lo llama ese hilo. Capa fría: una llamada por `probe` o por entrega.
pub trait AnfitrionDelEnlace: Send {
    /// Los Sparks propios que se ofrecen a una pregunta ajena (`emparejar_local`). Acotado: es
    /// trabajo bloqueante dentro del hilo (5.2).
    ///
    /// # Errors
    /// El fallo del almacén, en texto (el núcleo contesta `tengo:false` y lo registra).
    fn emparejar(&mut self, vector: &[f32]) -> Result<Vec<SparkCompartido>, String>;

    /// Anota una entrega servida (`hive_serves`). Best-effort: un fallo no tumba la entrega.
    ///
    /// # Errors
    /// El fallo del almacén, en texto (el enlace deja la línea `serves_record_failed`).
    fn registrar_entregas(&mut self, orden: &OrdenDeRegistro) -> Result<(), String>;

    /// Suma al almacén el tráfico contado desde el volcado anterior. Todo o nada: si falla, el
    /// enlace devuelve el lote entero al núcleo y lo reintenta.
    ///
    /// # Errors
    /// El fallo del almacén, en texto.
    fn apuntar_trafico(&mut self, apuntes: &[Apunte]) -> Result<(), String>;

    /// Una línea para el registro del anfitrión (JSON con `event` del núcleo y del enlace, o el
    /// texto `[hive-daemon] ...` de la reconexión y `[hive-carnet] ...` del carnet).
    fn registrar(&mut self, linea: &str);
}

/// Configuración del enlace. Los plazos por defecto son los de producción; las pruebas los
/// acortan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigDelEnlace {
    /// URL del bróker (`ENGRAM_HIVE_BROKER_URL`): `wss://`, o `ws://` solo contra el bucle local.
    pub url_del_broker: String,
    /// Lo que el núcleo necesita saber de sí mismo.
    pub nodo: ConfigDelNodo,
    /// Tiempos de la reconexión (backoff).
    pub reconexion: ConfigReconexion,
    /// Opciones del WebSocket: plazos de conectar, de apretón y de escritura, y topes.
    pub websocket: OpcionesWs,
    /// Cuánto se espera el cierre del bróker al cerrar.
    pub plazo_de_cierre: Duration,
    /// Latencia máxima con que se atiende una orden mientras se lee del socket.
    pub tick: Duration,
    /// Cada cuánto se mira, sin sesiones en vuelo, si toca renovar el carnet de forma proactiva.
    pub intervalo_de_renovacion: Duration,
    /// Cada cuánto se vuelca al almacén el tráfico contado (además de al apagarse).
    pub intervalo_de_trafico: Duration,
}

/// Plazo de la renovación proactiva: con menos de esto por delante, el carnet se renueva cuando
/// no hay sesiones en vuelo, para que la renovación no caiga en mitad de una pregunta (5.2).
pub const RENOVACION_PROACTIVA: Duration = Duration::from_secs(5 * 60);

impl ConfigDelEnlace {
    /// La configuración de producción para `url_del_broker` y el nodo `nodo`: 5 s para conectar
    /// y para el apretón, 2 s de escritura (un socket que no avanza en 2 s está roto, y así el
    /// apagado queda acotado), 1 s de cierre, `TICK` de 20 ms, renovación proactiva mirada cada
    /// minuto y tráfico volcado cada 30 s.
    pub fn nueva(url_del_broker: &str, nodo: ConfigDelNodo) -> ConfigDelEnlace {
        ConfigDelEnlace {
            url_del_broker: url_del_broker.to_owned(),
            nodo,
            reconexion: ConfigReconexion::default(),
            websocket: OpcionesWs {
                plazos: Plazos {
                    conexion: Duration::from_secs(5),
                    inactividad: Duration::from_secs(2),
                },
                plazo_apreton: Duration::from_secs(5),
                tope_trama: TOPE_MENSAJE_DEL_ENLACE,
                tope_mensaje: TOPE_MENSAJE_DEL_ENLACE,
                ..OpcionesWs::default()
            },
            plazo_de_cierre: Duration::from_secs(1),
            tick: Duration::from_millis(20),
            intervalo_de_renovacion: Duration::from_secs(60),
            intervalo_de_trafico: Duration::from_secs(30),
        }
    }
}

/// Lo que se inyecta al enlace y se mueve a su hilo.
pub struct PiezasDelEnlace {
    /// La identidad del nodo ya cargada (quien aloja decide si hay alta).
    pub identidad: Identidad,
    /// Quien renueva el carnet de verdad (en producción, `colmena::panel::RenovadorDelPanel`).
    pub renovador: Box<dyn RenovadorDeCarnet + Send>,
    /// De dónde sale el JWKS del panel ante un `kid` desconocido (en producción,
    /// `colmena::panel::JwksDelPanel`); `None` deja el `kid` desconocido como rechazo final.
    pub origen_jwks: Option<Box<dyn OrigenDeJwks + Send>>,
    /// Quien aloja el enlace.
    pub anfitrion: Box<dyn AnfitrionDelEnlace>,
    /// El reloj de pared (en producción, `RelojDelSistema`).
    pub reloj: Box<dyn Reloj + Send>,
}

/// Por qué no arrancó el enlace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorDelEnlace {
    /// La URL del bróker no se puede leer o no es `ws(s)://`.
    UrlInvalida(String),
    /// `ws://` hacia otra máquina: el carnet viajaría en claro.
    TransporteInseguro,
    /// La identidad no sirve para la Colmena (sin tenant en el carnet).
    Identidad(String),
    /// El sistema no dejó crear el hilo.
    Hilo(String),
}

impl fmt::Display for ErrorDelEnlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorDelEnlace::UrlInvalida(e) => write!(f, "URL del bróker no válida: {e}"),
            ErrorDelEnlace::TransporteInseguro => write!(
                f,
                "transporte inseguro del bróker: usa wss:// (ws:// solo contra el bucle local)"
            ),
            ErrorDelEnlace::Identidad(e) => write!(f, "identidad del nodo no válida: {e}"),
            ErrorDelEnlace::Hilo(e) => write!(f, "no se pudo crear el hilo de la Colmena: {e}"),
        }
    }
}

impl std::error::Error for ErrorDelEnlace {}

/// Una pregunta a la Colmena, como la pide quien aloja el enlace.
#[derive(Debug, Clone, PartialEq)]
pub struct PeticionDePregunta {
    /// El vector de la consulta.
    pub vector: Vec<f32>,
    /// Presupuesto total de la pregunta.
    pub presupuesto: Duration,
    /// Ventana de ofertas (el núcleo la recorta al presupuesto).
    pub ventana: Duration,
}

/// Por qué una respuesta no llegó.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FalloDeRespuesta {
    /// La cola de órdenes estaba llena: la orden ni entró.
    ColaLlena,
    /// Venció el plazo de quien espera (la orden sigue su curso en el hilo).
    Vencida,
    /// El hilo ya no está (parado o caído): nadie va a contestar.
    SinEnlace,
}

impl FalloDeRespuesta {
    /// Texto del fallo para el registro y `admin.status`.
    ///
    /// Único dueño de la traducción: el aval y la pregunta explícita cuentan el mismo fallo del
    /// enlace y no deben diverger en palabras. `Vencida` es genérico aquí; el aval lo
    /// concreta («...al aval a tiempo») porque ahí se sabe qué se esperaba.
    #[must_use]
    pub fn motivo(self) -> &'static str {
        match self {
            FalloDeRespuesta::ColaLlena => "la cola de órdenes de la Colmena está llena",
            FalloDeRespuesta::Vencida => "el hilo de la Colmena no contestó a tiempo",
            FalloDeRespuesta::SinEnlace => "el hilo de la Colmena no está en marcha",
        }
    }
}

/// Una respuesta que el hilo de la Colmena dará más tarde.
#[derive(Debug)]
pub struct RespuestaEnCurso<T> {
    receptor: Result<Receiver<T>, FalloDeRespuesta>,
}

impl<T> RespuestaEnCurso<T> {
    /// Una respuesta que ya falló sin llegar a pedirse (pruebas de quien aloja el enlace).
    #[cfg(test)]
    pub(crate) fn fallida(fallo: FalloDeRespuesta) -> RespuestaEnCurso<T> {
        RespuestaEnCurso {
            receptor: Err(fallo),
        }
    }

    /// Una respuesta que llegará por `receptor` (pruebas de quien aloja el enlace).
    #[cfg(test)]
    pub(crate) fn por(receptor: Receiver<T>) -> RespuestaEnCurso<T> {
        RespuestaEnCurso {
            receptor: Ok(receptor),
        }
    }

    /// Espera la respuesta como mucho `plazo`.
    ///
    /// # Errors
    /// [`FalloDeRespuesta`]: la orden no entró, venció el plazo o el hilo ya no está.
    pub fn recoger(&self, plazo: Duration) -> Result<T, FalloDeRespuesta> {
        match &self.receptor {
            Err(fallo) => Err(*fallo),
            Ok(rx) => rx.recv_timeout(plazo).map_err(|e| match e {
                RecvTimeoutError::Timeout => FalloDeRespuesta::Vencida,
                RecvTimeoutError::Disconnected => FalloDeRespuesta::SinEnlace,
            }),
        }
    }
}

/// Contadores del propio enlace (los del protocolo son del núcleo, en `rele`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContadoresDelEnlace {
    /// Intentos de abrir el WebSocket.
    pub intentos_de_conexion: u64,
    /// Órdenes rechazadas porque la cola estaba llena.
    pub ordenes_rechazadas: u64,
    /// Mensajes de texto del bróker que no eran un sobre legible.
    pub mensajes_ilegibles: u64,
    /// Mensajes binarios del bróker (el contrato es de texto): se descartan.
    pub mensajes_binarios: u64,
    /// Envíos y cierres corteses que fallaron (el socket se da por roto).
    pub envios_fallidos: u64,
    /// Mensajes que el núcleo pidió enviar sin socket abierto.
    pub envios_sin_socket: u64,
    /// Fallos al anotar una entrega servida en el almacén.
    pub registros_fallidos: u64,
    /// Volcados del tráfico que fallaron (lo que llevaban se reintenta).
    pub volcados_de_trafico_fallidos: u64,
    /// Líneas de la renovación del carnet que no cupieron en su búfer.
    pub lineas_perdidas: u64,
    /// Re-autenticaciones aceptadas por el bróker.
    pub reautenticaciones: u64,
    /// Entradas encadenadas descartadas por superar el tope de una vuelta.
    pub entradas_descartadas: u64,
    /// Peor paso del núcleo (una entrada), en microsegundos.
    pub paso_mas_lento_us: u64,
    /// Peor emparejado contra el almacén, en microsegundos.
    pub emparejado_mas_lento_us: u64,
}

impl ContadoresDelEnlace {
    /// Los contadores como JSON.
    pub fn a_json(&self) -> Valor {
        let n = |x: u64| Valor::Numero(x as f64);
        objeto([
            ("intentos_de_conexion", n(self.intentos_de_conexion)),
            ("ordenes_rechazadas", n(self.ordenes_rechazadas)),
            ("mensajes_ilegibles", n(self.mensajes_ilegibles)),
            ("mensajes_binarios", n(self.mensajes_binarios)),
            ("envios_fallidos", n(self.envios_fallidos)),
            ("envios_sin_socket", n(self.envios_sin_socket)),
            ("registros_fallidos", n(self.registros_fallidos)),
            (
                "volcados_de_trafico_fallidos",
                n(self.volcados_de_trafico_fallidos),
            ),
            ("lineas_perdidas", n(self.lineas_perdidas)),
            ("reautenticaciones", n(self.reautenticaciones)),
            ("entradas_descartadas", n(self.entradas_descartadas)),
            ("paso_mas_lento_us", n(self.paso_mas_lento_us)),
            ("emparejado_mas_lento_us", n(self.emparejado_mas_lento_us)),
        ])
    }
}

/// El estado del enlace como datos, para `admin.status` (bloque `hive`).
#[derive(Debug, Clone)]
pub struct EstadoDelEnlace {
    /// Estado de la reconexión (conectado, revocado, peer, reintento...).
    pub supervisor: EstadoDelSupervisor,
    /// Estado del carnet propio.
    pub carnet: Option<EstadoDelCarnet>,
    /// Estado del núcleo (`rele`).
    pub nodo: Option<InstantaneaDelNodo>,
    /// Contadores del enlace.
    pub contadores: ContadoresDelEnlace,
    /// Motivo si el hilo murió por un pánico.
    pub caido: Option<String>,
    /// El hilo terminó (parado o caído).
    pub terminado: bool,
}

impl EstadoDelEnlace {
    fn inicial() -> EstadoDelEnlace {
        // El enlace solo existe con la colmena activada: hasta la primera publicación del hilo la
        // instantánea ya lo dice, en vez de enseñar `enabled:false` unos milisegundos (la
        // reconexión no se activa hasta recibir `Arrancar`).
        let mut supervisor = Reconexion::nueva(ConfigReconexion::default()).estado();
        supervisor.activada = true;
        EstadoDelEnlace {
            supervisor,
            carnet: None,
            nodo: None,
            contadores: ContadoresDelEnlace::default(),
            caido: None,
            terminado: false,
        }
    }

    /// El bloque `hive`: la forma de Node (`EstadoDelSupervisor::a_json` con el carnet) más `rele`,
    /// `enlace` y, si el hilo murió, `connected:false` y `error`.
    pub fn a_json(&self) -> Valor {
        let mut supervisor = self.supervisor.clone();
        if self.caido.is_some() {
            supervisor.conectado = false;
        }
        let mut v = supervisor.a_json(self.carnet.as_ref().map(EstadoDelCarnet::a_json));
        if let Valor::Objeto(o) = &mut v {
            if let Some(nodo) = &self.nodo {
                o.insertar("rele", nodo.a_json());
            }
            o.insertar("enlace", self.contadores.a_json());
            if let Some(motivo) = &self.caido {
                o.insertar("error", Valor::Texto(motivo.clone()));
            }
        }
        v
    }

    /// ¿Hay saludo completo con el bróker ahora mismo?
    pub fn conectado(&self) -> bool {
        self.caido.is_none() && self.supervisor.conectado
    }
}

/// Órdenes locales hacia el hilo.
enum OrdenAlEnlace {
    Preguntar {
        peticion: PeticionDePregunta,
        respuesta: SyncSender<ResultadoDelAsker>,
    },
    Avalar {
        ask_id: String,
        owner: String,
        respuesta: SyncSender<ResultadoDelAval>,
    },
    Parar,
}

/// Lo que comparten el hilo y quien lo aloja: atómicos y un cerrojo breve con la instantánea (nunca
/// se sostiene durante E/S).
struct Compartido {
    parar: AtomicBool,
    ordenes_rechazadas: AtomicU64,
    estado: Mutex<EstadoDelEnlace>,
}

/// Suelta el aviso de fin al soltarse, también si el hilo se desenrolla por un pánico.
struct AvisoDeFin(SyncSender<()>);

impl Drop for AvisoDeFin {
    fn drop(&mut self) {
        let _ = self.0.try_send(());
    }
}

/// El enlace en marcha: la puerta de quien lo aloja.
pub struct Enlace {
    ordenes: SyncSender<OrdenAlEnlace>,
    compartido: Arc<Compartido>,
    hilo: Option<JoinHandle<()>>,
    fin: Receiver<()>,
}

/// La URL del bróker, si se puede usar.
fn url_admitida(texto: &str) -> Result<Url, ErrorDelEnlace> {
    let url = Url::leer(texto).map_err(|e| ErrorDelEnlace::UrlInvalida(e.to_string()))?;
    match url.esquema() {
        Esquema::Ws | Esquema::Wss => {}
        Esquema::Http | Esquema::Https => {
            return Err(ErrorDelEnlace::UrlInvalida(
                "el bróker se alcanza por ws:// o wss://".to_owned(),
            ))
        }
    }
    if !crate::colmena::transporte_admitido(&url) {
        return Err(ErrorDelEnlace::TransporteInseguro);
    }
    Ok(url)
}

impl Enlace {
    /// Arranca el hilo de la Colmena, que conecta y reconecta solo hasta que se le pare.
    ///
    /// # Errors
    /// [`ErrorDelEnlace`]: URL no válida o insegura, identidad sin tenant, o el sistema no dejó
    /// crear el hilo.
    pub fn arrancar(
        cfg: ConfigDelEnlace,
        piezas: PiezasDelEnlace,
    ) -> Result<Enlace, ErrorDelEnlace> {
        let url = url_admitida(&cfg.url_del_broker)?;
        tenant_del_carnet(piezas.identidad.carnet()).map_err(ErrorDelEnlace::Identidad)?;
        let (ordenes, cola) = sync_channel(CAPACIDAD_DE_LA_COLA);
        let (aviso, fin) = sync_channel(1);
        let compartido = Arc::new(Compartido {
            parar: AtomicBool::new(false),
            ordenes_rechazadas: AtomicU64::new(0),
            estado: Mutex::new(EstadoDelEnlace::inicial()),
        });
        let del_hilo = Arc::clone(&compartido);
        let hilo = thread::Builder::new()
            .name("colmena".to_owned())
            .spawn(move || {
                let _aviso = AvisoDeFin(aviso);
                let estado = Arc::clone(&del_hilo);
                let resultado = crate::panico::capturar(move || {
                    hilo::correr(cfg, url, piezas, cola, del_hilo);
                });
                let mut e = bloquear(&estado.estado);
                if let Err(causa) = resultado {
                    e.caido = Some(format!("el hilo de la Colmena cayó por un pánico: {causa}"));
                }
                e.terminado = true;
            })
            .map_err(|e| ErrorDelEnlace::Hilo(e.to_string()))?;
        Ok(Enlace {
            ordenes,
            compartido,
            hilo: Some(hilo),
            fin,
        })
    }

    /// Deja una orden en la cola; llena o sin hilo, la orden no entra y se dice por qué.
    fn encolar<T>(
        &self,
        hacer: impl FnOnce(SyncSender<T>) -> OrdenAlEnlace,
    ) -> RespuestaEnCurso<T> {
        let (tx, rx) = sync_channel(1);
        let receptor = match self.ordenes.try_send(hacer(tx)) {
            Ok(()) => Ok(rx),
            Err(TrySendError::Full(_)) => {
                self.compartido
                    .ordenes_rechazadas
                    .fetch_add(1, Ordering::Relaxed);
                Err(FalloDeRespuesta::ColaLlena)
            }
            Err(TrySendError::Disconnected(_)) => Err(FalloDeRespuesta::SinEnlace),
        };
        RespuestaEnCurso { receptor }
    }

    /// Lanza una pregunta a la Colmena. Sin conexión, el núcleo la resuelve en el acto sin
    /// resultados.
    pub fn preguntar(&self, peticion: PeticionDePregunta) -> RespuestaEnCurso<ResultadoDelAsker> {
        self.encolar(|respuesta| OrdenAlEnlace::Preguntar {
            peticion,
            respuesta,
        })
    }

    /// Avala la entrega de `owner` en `ask_id` (`usage endorsed:true`).
    pub fn avalar(&self, ask_id: &str, owner: &str) -> RespuestaEnCurso<ResultadoDelAval> {
        self.encolar(|respuesta| OrdenAlEnlace::Avalar {
            ask_id: ask_id.to_owned(),
            owner: owner.to_owned(),
            respuesta,
        })
    }

    /// El estado actual (la última instantánea publicada por el hilo).
    pub fn estado(&self) -> EstadoDelEnlace {
        let mut e = bloquear(&self.compartido.estado).clone();
        e.contadores.ordenes_rechazadas =
            self.compartido.ordenes_rechazadas.load(Ordering::Relaxed);
        e
    }

    /// Para el hilo y espera su fin como mucho `plazo`. `true` si terminó (y se unió); `false` si
    /// venció el plazo: el hilo se suelta y terminará por su cuenta en cuanto salga de la espera
    /// de red en curso (todas tienen plazo).
    pub fn parar(mut self, plazo: Duration) -> bool {
        self.pedir_parada();
        let terminado = match self.fin.recv_timeout(plazo) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => true,
            Err(RecvTimeoutError::Timeout) => false,
        };
        if let Some(hilo) = self.hilo.take() {
            if terminado {
                // El aviso se da al final del hilo: la unión es inmediata. `Err` solo significa que
                // el hilo terminó en pánico (el `AvisoDeFin` ya lo despertó); en el apagado no hay
                // nada que hacer con ese resultado.
                let _ = hilo.join();
            }
        }
        terminado
    }

    fn pedir_parada(&self) {
        self.compartido.parar.store(true, Ordering::Release);
        // Si la cola está llena basta la bandera: el hilo la mira en cada vuelta.
        let _ = self.ordenes.try_send(OrdenAlEnlace::Parar);
    }
}

impl Drop for Enlace {
    /// Soltar el enlace sin `parar` también lo para, sin esperar a que termine.
    fn drop(&mut self) {
        if self.hilo.is_some() {
            self.pedir_parada();
        }
    }
}

impl fmt::Debug for Enlace {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Enlace")
            .field("en_marcha", &self.hilo.is_some())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod pruebas;
