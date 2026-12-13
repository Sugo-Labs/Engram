//! La red del bróker: el oyente (con caída y vuelta en el mismo puerto, y rechazo inmediato de
//! conexiones), una conexión WebSocket por hilo y el corte de todas.
//!
//! Hilos y cierres (la disciplina de `rust.md` B.7, aunque esto sea código de pruebas):
//! - el ACEPTADOR es dueño del oyente; acepta sin bloquear (cada [`PASO`]) para ver a tiempo la
//!   parada, una caída pedida o la vuelta;
//! - cada CONEXIÓN tiene su hilo, dueño de la lectura: espera datos en el socket con plazo
//!   ([`TICK`]), lee lo que haya bajo el cerrojo del WebSocket, lo SUELTA y reparte cada mensaje
//!   bajo el cerrojo del estado (nunca al revés: orden de cerrojos estado → WebSocket). Los demás
//!   hilos le escriben directamente por [`Conexion::enviar`], sin esperar a su vuelta;
//! - un cierre lo pide quien quiera ([`Conexion::pedir_cierre`]) y lo hace el hilo de la conexión
//!   con el apretón de cierre completo y plazo: el motivo y el código llegan enteros al nodo;
//! - [`Red::parar`] corta todo y los hilos salen en su siguiente vuelta; el `Broker` los une con
//!   plazo. Cada cima de hilo captura su pánico y lo deja como suceso `panico`.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use engram_motor::json::{objeto, Valor};
use engram_motor::panico;
use engram_motor::plazos::limite_tras;
use engram_motor::red::websocket::{CodigoCierre, ErrorWebSocket, Lectura, OpcionesWs, WebSocket};
use engram_motor::red::Flujo;
use engram_motor::sincro::bloquear;

use super::forma::t;
use super::{Nucleo, MAX_PAYLOAD_WS};

/// Cada cuánto mira el aceptador si hay conexión, parada, caída o vuelta.
const PASO: Duration = Duration::from_millis(2);
/// Espera máxima de una vuelta del hilo de una conexión: acota cuánto tarda en ver un cierre
/// pedido, un plazo vencido, un corte o la parada.
const TICK: Duration = Duration::from_millis(20);
/// Plazo del apretón de apertura y de cada escritura o lectura del socket.
const PLAZO_SOCKET: Duration = Duration::from_secs(5);
/// Espera al eco del cierre que pide el bróker.
const PLAZO_CIERRE: Duration = Duration::from_secs(2);
/// Mensajes que lee una vuelta como mucho antes de repartirlos (cota del lazo de lectura).
const LECTURAS_POR_VUELTA: usize = 64;

/// Código de cierre que se anota cuando la conexión se fue sin trama de cierre (el 1006 de `ws`).
const SIN_CIERRE: u16 = 1006;
/// Código que se anota si el cierre llegó sin código (el 1005 de `ws`).
const SIN_CODIGO: u16 = 1005;

/// Una conexión WebSocket aceptada. La lee solo su hilo; le escribe cualquiera.
pub struct Conexion {
    pub id: u64,
    ws: Mutex<WebSocket<TcpStream>>,
    /// Clon del socket: la espera de datos de su hilo y el corte desde fuera.
    socket: TcpStream,
    /// Se le puede enviar (el `readyState === OPEN` de `ws`): deja de estarlo al pedir el cierre
    /// o al cortarla.
    abierta: AtomicBool,
    /// Cortada sin cierre (`terminate`): su hilo sale en la siguiente vuelta.
    cortada: AtomicBool,
    /// Modo mudo: su hilo ya no lee nada.
    muda: AtomicBool,
    cierre: Mutex<Option<(CodigoCierre, String)>>,
}

impl Conexion {
    /// Manda un mensaje de texto si sigue abierta. Un fallo de escritura deja el WebSocket
    /// cerrado y su hilo lo ve en la siguiente lectura (como el `send` de `ws` sin callback).
    pub fn enviar(&self, texto: &str) {
        if self.abierta.load(Ordering::SeqCst) {
            let _ = bloquear(&self.ws).enviar_texto(texto);
        }
    }

    /// Pide el cierre con `codigo` y `motivo`; desde ya no se le envía nada más.
    pub fn pedir_cierre(&self, codigo: u16, motivo: &str) {
        if !self.abierta.swap(false, Ordering::SeqCst) {
            return;
        }
        match CodigoCierre::nuevo(codigo) {
            Some(c) => *bloquear(&self.cierre) = Some((c, motivo.to_owned())),
            // Un código que no cabe en una trama de cierre no tiene cierre limpio: se corta.
            None => self.cortar(),
        }
    }

    /// Corta la conexión sin cierre (el `terminate` de `ws`).
    pub fn cortar(&self) {
        self.abierta.store(false, Ordering::SeqCst);
        self.cortada.store(true, Ordering::SeqCst);
        let _ = self.socket.shutdown(Shutdown::Both);
    }

    /// Deja de leer (modo mudo).
    pub fn enmudecer(&self) {
        self.muda.store(true, Ordering::SeqCst);
    }
}

/// El control de la red que comparten el estado, el aceptador y el `Broker`.
pub struct Red {
    puerto: u16,
    vivas: Mutex<HashMap<u64, Arc<Conexion>>>,
    /// Caída pedida y aún no atendida por el aceptador.
    caida: Mutex<Option<Duration>>,
    rechazar_hasta: Mutex<Option<Instant>>,
    parando: AtomicBool,
    /// Cuántas veces se cortaron todas: una conexión aceptada antes de un corte y registrada
    /// después (su apretón estaba en curso) se corta al registrarse.
    cortes: AtomicU64,
    hilos: Mutex<Vec<JoinHandle<()>>>,
}

impl Red {
    pub fn nueva(puerto: u16) -> Red {
        Red {
            puerto,
            vivas: Mutex::new(HashMap::new()),
            caida: Mutex::new(None),
            rechazar_hasta: Mutex::new(None),
            parando: AtomicBool::new(false),
            cortes: AtomicU64::new(0),
            hilos: Mutex::new(Vec::new()),
        }
    }

    fn cortar_todas(&self) {
        self.cortes.fetch_add(1, Ordering::SeqCst);
        for c in bloquear(&self.vivas).values() {
            c.cortar();
        }
    }

    /// Se cae `d`: corta todas y el aceptador deja de escuchar hasta que pase.
    pub fn caer(&self, d: Duration) {
        *bloquear(&self.caida) = Some(d);
        self.cortar_todas();
    }

    /// Rechaza toda conexión nueva durante `d` y corta las vivas.
    pub fn rechazar(&self, d: Duration) {
        *bloquear(&self.rechazar_hasta) = Some(limite_tras(Instant::now(), d));
        self.cortar_todas();
    }

    /// Para el aceptador y corta todas las conexiones.
    pub fn parar(&self) {
        self.parando.store(true, Ordering::SeqCst);
        self.cortar_todas();
    }

    fn parando(&self) -> bool {
        self.parando.load(Ordering::SeqCst)
    }

    /// Los hilos de las conexiones (para unirlos al soltar el bróker).
    pub fn hilos(&self) -> Vec<JoinHandle<()>> {
        std::mem::take(&mut *bloquear(&self.hilos))
    }
}

/// Une `hilo` si termina antes de `limite`; si no, lo suelta y devuelve `false`.
pub fn unir_antes_de(hilo: JoinHandle<()>, limite: Instant) -> bool {
    // Cota: cada vuelta duerme un paso; al vencer `limite` sale.
    while !hilo.is_finished() && Instant::now() < limite {
        thread::sleep(PASO);
    }
    hilo.is_finished() && hilo.join().is_ok()
}

/// Enlaza `127.0.0.1:puerto` (0 = efímero) sin bloquear y devuelve el oyente y su puerto.
pub fn escuchar(puerto: u16) -> io::Result<(TcpListener, u16)> {
    let oyente = TcpListener::bind((Ipv4Addr::LOCALHOST, puerto))?;
    oyente.set_nonblocking(true)?;
    let puerto = oyente.local_addr()?.port();
    Ok((oyente, puerto))
}

/// Lanza el hilo aceptador con el oyente ya enlazado.
pub fn arrancar(nucleo: Arc<Nucleo>, oyente: TcpListener) -> JoinHandle<()> {
    thread::Builder::new()
        .name("broker-aceptador".to_owned())
        .spawn(move || {
            if let Err(mensaje) = panico::capturar(|| aceptar(&nucleo, oyente)) {
                panico_en(&nucleo, "aceptador", &mensaje);
            }
        })
        .expect("hilo aceptador del bróker")
}

fn panico_en(nucleo: &Nucleo, donde: &str, mensaje: &str) {
    nucleo.sucesos.emitir(
        "panico",
        objeto([("donde", t(donde)), ("mensaje", t(mensaje))]),
    );
}

/// El bucle del aceptador: acepta, rechaza en ventana de rechazo, cae y vuelve.
fn aceptar(n: &Arc<Nucleo>, oyente: TcpListener) {
    let mut oyente = Some(oyente);
    let mut vuelta: Option<Instant> = None;
    let mut siguiente_id = 0u64;
    // Cota: cada vuelta acepta una conexión o duerme un paso; sale con la parada.
    while !n.red.parando() {
        if let Some(d) = bloquear(&n.red.caida).take() {
            // Soltar el oyente cierra el puerto: los `connect` de los nodos fallan hasta la vuelta.
            oyente = None;
            vuelta = Some(limite_tras(Instant::now(), d));
        }
        let Some(o) = &oyente else {
            if vuelta.is_some_and(|v| Instant::now() >= v) {
                // El mismo puerto: si aún no se puede enlazar, se reintenta en el siguiente paso.
                if let Ok((o, _)) = escuchar(n.red.puerto) {
                    oyente = Some(o);
                    vuelta = None;
                    n.sucesos.emitir(
                        "levantado",
                        objeto([("puerto", Valor::Numero(f64::from(n.red.puerto)))]),
                    );
                    continue;
                }
            }
            thread::sleep(PASO);
            continue;
        };
        // Se lee ANTES de aceptar: un corte entre `accept` y el registro debe notarse.
        let cortes = n.red.cortes.load(Ordering::SeqCst);
        match o.accept() {
            Ok((socket, _)) => {
                let rechazando =
                    bloquear(&n.red.rechazar_hasta).is_some_and(|h| Instant::now() < h);
                if rechazando {
                    n.sucesos
                        .emitir("rechazada", Valor::Objeto(Default::default()));
                    let _ = socket.shutdown(Shutdown::Both);
                    continue;
                }
                siguiente_id += 1;
                lanzar_conexion(n, socket, siguiente_id, cortes);
            }
            // Sin conexión pendiente (o un fallo pasajero de `accept`): se espera un paso.
            Err(_) => thread::sleep(PASO),
        }
    }
}

/// Lanza el hilo de una conexión recién aceptada.
fn lanzar_conexion(n: &Arc<Nucleo>, socket: TcpStream, id: u64, cortes: u64) {
    let nucleo = Arc::clone(n);
    let lanzado = thread::Builder::new()
        .name(format!("broker-conexion-{id}"))
        .spawn(move || {
            if let Err(mensaje) = panico::capturar(|| atender(&nucleo, socket, id, cortes)) {
                panico_en(&nucleo, "conexion", &mensaje);
            }
        });
    match lanzado {
        Ok(hilo) => {
            let mut hilos = bloquear(&n.red.hilos);
            // Los terminados ya no hay que unirlos: la lista no crece sin cota en pruebas largas.
            hilos.retain(|h| !h.is_finished());
            hilos.push(hilo);
        }
        Err(e) => panico_en(n, "conexion", &format!("no se pudo crear el hilo: {e}")),
    }
}

/// La vida de una conexión: apretón, registro, bucle y baja.
/// `cortes`: los de la red al aceptarla (ver `Red::cortes`).
fn atender(n: &Nucleo, socket: TcpStream, id: u64, cortes: u64) {
    // En Windows el socket aceptado hereda el modo sin bloqueo del oyente.
    let preparado = socket
        .set_nonblocking(false)
        .and_then(|()| socket.set_read_timeout(Some(PLAZO_SOCKET)))
        .and_then(|()| socket.set_write_timeout(Some(PLAZO_SOCKET)))
        .and_then(|()| socket.set_nodelay(true))
        .and_then(|()| Ok((socket.try_clone()?, socket.try_clone()?)));
    // Dos clones: uno para cortarla desde fuera y otro, del hilo, para esperar datos.
    let Ok((para_cortar, mut para_esperar)) = preparado else {
        return;
    };
    let opciones = OpcionesWs {
        plazo_apreton: PLAZO_SOCKET,
        tope_trama: MAX_PAYLOAD_WS,
        tope_mensaje: MAX_PAYLOAD_WS,
        ..OpcionesWs::default()
    };
    // Un apretón inválido no llega a ser conexión del bróker (como en `ws`): no deja suceso.
    let Ok(ws) = WebSocket::aceptar(socket, &opciones) else {
        return;
    };
    let c = Arc::new(Conexion {
        id,
        ws: Mutex::new(ws),
        socket: para_cortar,
        abierta: AtomicBool::new(true),
        cortada: AtomicBool::new(false),
        muda: AtomicBool::new(false),
        cierre: Mutex::new(None),
    });
    bloquear(&n.red.vivas).insert(id, Arc::clone(&c));
    // Un corte (caída, rechazo o parada) durante su apretón no la vio en `vivas`.
    if n.red.parando() || n.red.cortes.load(Ordering::SeqCst) != cortes {
        c.cortar();
    }
    bloquear(&n.estado).al_abrir(&c);
    let codigo = bucle(n, &c, &mut para_esperar);
    bloquear(&n.red.vivas).remove(&id);
    let _ = c.socket.shutdown(Shutdown::Both);
    if let Some(codigo) = codigo {
        bloquear(&n.estado).al_cerrar(&c, codigo);
    }
}

/// El bucle de la conexión. Devuelve el código con el que terminó, o `None` si el bróker se para
/// (nadie va a leer ya sus sucesos).
fn bucle(n: &Nucleo, c: &Arc<Conexion>, espera: &mut TcpStream) -> Option<u16> {
    // Cota: cada vuelta espera como mucho un TICK; sale al cerrarse, cortarse o pararse.
    loop {
        if n.red.parando() {
            return None;
        }
        if c.cortada.load(Ordering::SeqCst) {
            return Some(SIN_CIERRE);
        }
        if let Some((codigo, motivo)) = bloquear(&c.cierre).take() {
            return Some(cerrar(c, codigo, &motivo));
        }
        bloquear(&n.estado).vigilar(c, Instant::now());
        if c.muda.load(Ordering::SeqCst) {
            thread::sleep(TICK);
            continue;
        }
        let (lecturas, fin) = leer(c);
        if lecturas.is_empty() && fin.is_none() {
            match espera.esperar_datos(limite_tras(Instant::now(), TICK)) {
                Ok(_) => continue,
                Err(_) => return Some(SIN_CIERRE),
            }
        }
        for lectura in lecturas {
            // Lo que llega tras pedir un cierre o enmudecer ya no se atiende.
            if !c.abierta.load(Ordering::SeqCst) || c.muda.load(Ordering::SeqCst) {
                break;
            }
            let mut estado = bloquear(&n.estado);
            match lectura {
                Lectura::Texto(texto) => estado.mensaje(c, &texto),
                Lectura::Binario(_) => estado.binario(c),
                Lectura::Ping(_)
                | Lectura::Pong(_)
                | Lectura::PlazoVencido
                | Lectura::Cerrado(_) => {}
            }
        }
        if let Some(fin) = fin {
            return Some(fin);
        }
    }
}

/// Lee sin esperar todo lo que ya está (como mucho [`LECTURAS_POR_VUELTA`] lecturas) con el
/// cerrojo del WebSocket, y lo suelta antes de repartir. `fin`: la conexión terminó con ese código.
///
/// Con el plazo ya vencido, `leer` vuelve tras UNA lectura del socket aunque esta completara una
/// trama: si lo pendiente cambió hubo progreso y se vuelve a leer; si no, no hay nada entero y se
/// puede esperar al socket sin dejar un mensaje recibido parado una vuelta entera.
fn leer(c: &Conexion) -> (Vec<Lectura>, Option<u16>) {
    let mut ws = bloquear(&c.ws);
    let mut lecturas = Vec::new();
    for _ in 0..LECTURAS_POR_VUELTA {
        let antes = ws.bytes_pendientes();
        match ws.leer(Instant::now()) {
            Ok(Lectura::PlazoVencido) if ws.bytes_pendientes() == antes => break,
            Ok(Lectura::PlazoVencido) => {}
            // El cliente cerró: el WebSocket ya le devolvió el cierre.
            Ok(Lectura::Cerrado(cierre)) => {
                return (
                    lecturas,
                    Some(cierre.codigo.map_or(SIN_CODIGO, CodigoCierre::valor)),
                )
            }
            Ok(lectura) => lecturas.push(lectura),
            // Violación del cliente: el WebSocket ya le cerró con su código.
            Err(ErrorWebSocket::Protocolo { codigo, .. }) => {
                return (lecturas, Some(codigo.valor()))
            }
            Err(_) => return (lecturas, Some(SIN_CIERRE)),
        }
    }
    (lecturas, None)
}

/// El cierre que pidió el bróker, con apretón completo: devuelve el código del eco del nodo (el
/// que anota el `close` de `ws`), o 1006 si no llegó a tiempo.
fn cerrar(c: &Conexion, codigo: CodigoCierre, motivo: &str) -> u16 {
    let eco = bloquear(&c.ws).cerrar(codigo, motivo, limite_tras(Instant::now(), PLAZO_CIERRE));
    match eco {
        Ok(Some(cierre)) => cierre.codigo.map_or(SIN_CODIGO, CodigoCierre::valor),
        Ok(None) | Err(_) => SIN_CIERRE,
    }
}
