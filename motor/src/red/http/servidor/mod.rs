//! Servidor HTTP/1.1 propio y mínimo, solo de loopback: lo que pide el panel local y nada más
//! (`GET`/`POST`/`PUT`/`OPTIONS`, cuerpos con `Content-Length`, respuestas enteras con
//! `Content-Length`, conexiones persistentes, sin compresión, rangos, subidas ni `Transfer-Encoding`).
//!
//! No sabe de Engram: recibe un [`Manejador`] que convierte una [`PeticionHttp`] en una
//! [`RespuestaHttp`]. La sintaxis de HTTP/1.1 vive en `cabeza` (compartida con el cliente) y aquí
//! solo está lo propio del lado servidor.
//!
//! Hilos (regla de la casa: papel fijo y acotado): UNO de aceptación y UNO por conexión, con tope
//! de conexiones simultáneas (lo que pasa del tope se cierra en el acto y se cuenta). Cada hilo
//! de conexión es dueño de su socket y de su lector; al cerrar el servidor se corta el socket de
//! todos (se despiertan de su lectura) y se espera, con tope, a que terminen.
//!
//! Todo acotado: la espera a la primera petición ([`LimitesServidor::espera_primera_peticion`]) y
//! entre peticiones de una conexión persistente ([`LimitesServidor::inactividad`]), la recepción de
//! cada petición ([`LimitesServidor::plazo_peticion`]), la escritura de cada respuesta
//! ([`LimitesServidor::plazo_total_escritura`]) y el número de peticiones por conexión. Nada falla
//! en silencio: [`Contadores`] cuenta lo aceptado, lo rechazado, lo descartado, lo malformado, los
//! plazos y los pánicos, y [`Suceso`] avisa al manejador de lo que merece una línea de registro.
//!
//! Puerta pública: [`ServidorHttp`], [`Manejador`], [`ContextoConexion`], [`Suceso`],
//! [`LimitesServidor`], [`Contadores`], [`PeticionHttp`], [`RespuestaHttp`], [`MetodoHttp`],
//! [`Consulta`], [`ErrorPeticion`], [`ErrorServidor`], [`decodificar_componente`].

use std::collections::HashMap;
use std::io::{ErrorKind, Read};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::panico;
use crate::plazos::{
    escribir_antes_de, limite_tras, vaciar_acotado, PLAZO_DE_VACIADO, TOPE_DE_VACIADO,
};
use crate::red::flujo::Flujo;
use crate::red::freno::Freno;
use crate::red::lector::Lector;
use crate::sincro::bloquear;

mod error;
mod peticion;
#[cfg(test)]
mod pruebas;
mod respuesta;

pub use error::{ErrorPeticion, ErrorServidor};
pub use peticion::{
    decodificar_componente, normalizar_ruta, Consulta, LimitesPeticion, MetodoHttp, PeticionHttp,
};
pub use respuesta::RespuestaHttp;

pub(crate) use peticion::leer_peticion;

/// Quién atiende las peticiones y recibe los avisos del servidor.
pub trait Manejador: Send + Sync {
    /// Convierte una petición en su respuesta. Se llama desde el hilo de la conexión; un pánico
    /// aquí se captura y se responde `500` (el servidor y las demás conexiones siguen).
    fn atender(&self, conexion: &ContextoConexion, peticion: &PeticionHttp) -> RespuestaHttp;

    /// Avisa de algo que merece registro. Por defecto, nada.
    fn suceso(&self, _suceso: &Suceso) {}
}

/// Lo que el manejador sabe de la conexión de una petición: de ahí sale la guarda de perímetro
/// (la dirección del socket no se falsifica; las cabeceras sí).
#[derive(Debug, Clone, Copy)]
pub struct ContextoConexion {
    /// Dirección del cliente.
    pub remoto: SocketAddr,
    /// Dirección local a la que se conectó (de ella sale el puerto real, también con puerto 0).
    pub local: SocketAddr,
}

/// Sucesos del servidor que merecen una línea de registro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Suceso {
    /// Una conexión se cerró en el acto por pasar del tope de conexiones simultáneas.
    RechazadaPorTope {
        /// El tope.
        tope: usize,
    },
    /// El manejador entró en pánico atendiendo una petición (se respondió `500`).
    ManejadorEnPanico {
        /// Mensaje del pánico.
        mensaje: String,
    },
    /// Entró en pánico una vuelta del hilo aceptador; se sigue aceptando con espera.
    AceptadorEnPanico {
        /// Mensaje del pánico.
        mensaje: String,
    },
    /// Falló `accept` (por ejemplo, sin descriptores libres); se reintenta con espera.
    FalloAlAceptar {
        /// Error del sistema.
        error: String,
    },
    /// No se pudo crear el hilo de una conexión; esa conexión se descarta.
    FalloAlCrearHilo {
        /// Error del sistema.
        error: String,
    },
    /// Una conexión se descartó sin atenderla: no se pudo duplicar su socket, leer la dirección
    /// del cliente o fijar sus plazos.
    ConexionDescartada {
        /// Qué falló, con el error del sistema.
        motivo: String,
    },
    /// Entró en pánico el hilo de una conexión fuera del manejador (o en su aviso); esa conexión
    /// se cierra y las demás siguen.
    ConexionEnPanico {
        /// Mensaje del pánico.
        mensaje: String,
    },
}

/// Espera por defecto a la PRIMERA petición de una conexión recién aceptada: un navegador manda
/// la suya en cuanto conecta, y una conexión muda (sondeo, pre-conexión que nadie usa) retenía
/// uno de los [`LimitesServidor::max_conexiones`] huecos el plazo entero de una petición, 30 s
/// (auditoría 09/12, M7-04).
pub const ESPERA_PRIMERA_PETICION: Duration = Duration::from_secs(5);

/// Plazo total por defecto para escribir UNA respuesta. El plazo por escritura solo acota cada
/// `write`; un cliente que lee a goteo (unos bytes por plazo) retenía el hilo sin tope total
/// (auditoría 09/12, M7-04). Un minuto: las respuestas del panel son de unos MiB por loopback y se
/// escriben en milisegundos, así que solo lo agota un cliente que ha dejado de leer.
pub const PLAZO_TOTAL_ESCRITURA: Duration = Duration::from_secs(60);

/// Límites y plazos del servidor. Todos tienen valor por defecto razonable para un panel local.
#[derive(Debug, Clone)]
pub struct LimitesServidor {
    /// Conexiones simultáneas (64: un navegador abre unas pocas).
    pub max_conexiones: usize,
    /// Peticiones por conexión persistente antes de cerrarla (1000).
    pub max_peticiones: usize,
    /// Espera máxima a la PRIMERA petición de una conexión ([`ESPERA_PRIMERA_PETICION`]).
    pub espera_primera_peticion: Duration,
    /// Espera máxima a la SIGUIENTE petición de una conexión persistente (15 s).
    pub inactividad: Duration,
    /// Plazo para recibir una petición entera, desde que llega su primer byte (30 s).
    pub plazo_peticion: Duration,
    /// Plazo de inactividad de cada lectura del socket (10 s): acota lo que una lectura puede
    /// sobrepasar el plazo de la petición.
    pub plazo_lectura: Duration,
    /// Plazo de cada escritura parcial (30 s): un cliente que no lee no retiene un hilo para siempre.
    pub plazo_escritura: Duration,
    /// Plazo total para escribir una respuesta entera ([`PLAZO_TOTAL_ESCRITURA`]).
    pub plazo_total_escritura: Duration,
    /// Máximo que `cerrar` espera a los hilos de las conexiones (2 s).
    pub espera_cierre: Duration,
    /// Topes de cada petición.
    pub peticion: LimitesPeticion,
}

impl Default for LimitesServidor {
    fn default() -> Self {
        LimitesServidor {
            max_conexiones: 64,
            max_peticiones: 1000,
            espera_primera_peticion: ESPERA_PRIMERA_PETICION,
            inactividad: Duration::from_secs(15),
            plazo_peticion: Duration::from_secs(30),
            plazo_lectura: Duration::from_secs(10),
            plazo_escritura: Duration::from_secs(30),
            plazo_total_escritura: PLAZO_TOTAL_ESCRITURA,
            espera_cierre: Duration::from_secs(2),
            peticion: LimitesPeticion::default(),
        }
    }
}

/// Foto de los contadores del servidor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Contadores {
    /// Conexiones aceptadas.
    pub aceptadas: u64,
    /// Conexiones cerradas en el acto por el tope.
    pub rechazadas_por_tope: u64,
    /// Conexiones descartadas sin atender: no se pudo duplicar el socket, leer la dirección del
    /// cliente, fijar sus plazos o crear su hilo.
    pub descartadas: u64,
    /// Peticiones atendidas por el manejador.
    pub peticiones: u64,
    /// Peticiones rechazadas por mal formadas, demasiado grandes o de versión no soportada.
    pub rechazadas: u64,
    /// Peticiones que vencieron su plazo de recepción o el de escritura de su respuesta.
    pub plazos_vencidos: u64,
    /// Pánicos capturados: los del manejador, los de una vuelta del hilo aceptador y los del hilo
    /// de una conexión.
    pub panicos: u64,
}

#[derive(Default)]
struct ContadoresAtomicos {
    aceptadas: AtomicU64,
    rechazadas_por_tope: AtomicU64,
    descartadas: AtomicU64,
    peticiones: AtomicU64,
    rechazadas: AtomicU64,
    plazos_vencidos: AtomicU64,
    panicos: AtomicU64,
}

/// Lo que comparten el aceptador, los hilos de las conexiones y el dueño del servidor.
struct Compartido {
    manejador: Arc<dyn Manejador>,
    limites: LimitesServidor,
    local: SocketAddr,
    parando: AtomicBool,
    /// Un clon del socket de cada conexión viva, para cortarlas desde fuera al cerrar.
    vivas: Mutex<HashMap<u64, TcpStream>>,
    hilos: AtomicUsize,
    contadores: ContadoresAtomicos,
}

/// Marca de un hilo del servidor. Al soltarla (también si el hilo muere por pánico o no llega a
/// nacer) da de baja su conexión de `vivas` y DESPUÉS baja el contador de hilos: `cerrar` espera a
/// que el contador llegue a cero y no debe verlo a cero con una conexión aún registrada.
///
/// La baja vive aquí y no al final del cuerpo del hilo (auditoría 09/12, M7-03): un pánico fuera
/// del manejador se saltaba ese final y el hueco del tope de conexiones no volvía nunca; tras
/// [`LimitesServidor::max_conexiones`] pánicos el panel rechazaba todo.
struct GuardaHilo {
    compartido: Arc<Compartido>,
    conexion: Option<u64>,
}

impl Drop for GuardaHilo {
    fn drop(&mut self) {
        if let Some(id) = self.conexion {
            bloquear(&self.compartido.vivas).remove(&id);
        }
        self.compartido.hilos.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Un servidor en marcha. Soltarlo lo cierra.
pub struct ServidorHttp {
    compartido: Arc<Compartido>,
    aceptador: Mutex<Option<JoinHandle<()>>>,
}

impl ServidorHttp {
    /// Enlaza `127.0.0.1:puerto` (0 = efímero) y empieza a aceptar. SOLO loopback, siempre: el
    /// servidor no tiene autenticación y su única defensa de red es no escuchar fuera.
    ///
    /// # Errors
    ///
    /// [`ErrorServidor::Enlazar`] (típico: puerto ocupado) o [`ErrorServidor::Hilo`].
    pub fn iniciar(
        puerto: u16,
        limites: LimitesServidor,
        manejador: Arc<dyn Manejador>,
    ) -> Result<ServidorHttp, ErrorServidor> {
        let oyente =
            TcpListener::bind((Ipv4Addr::LOCALHOST, puerto)).map_err(ErrorServidor::Enlazar)?;
        let local = oyente.local_addr().map_err(ErrorServidor::Enlazar)?;
        let compartido = Arc::new(Compartido {
            manejador,
            limites,
            local,
            parando: AtomicBool::new(false),
            vivas: Mutex::new(HashMap::new()),
            hilos: AtomicUsize::new(0),
            contadores: ContadoresAtomicos::default(),
        });
        // La marca se toma ANTES de lanzar el hilo: el cierre cuenta hilos y no debe ver cero con
        // uno a punto de nacer.
        compartido.hilos.fetch_add(1, Ordering::SeqCst);
        let guarda = GuardaHilo {
            compartido: Arc::clone(&compartido),
            conexion: None,
        };
        let para_hilo = Arc::clone(&compartido);
        let aceptador = std::thread::Builder::new()
            .name("engram-http-aceptador".to_string())
            .spawn(move || {
                let _guarda = guarda;
                bucle_de_aceptacion(&para_hilo, &oyente);
            })
            // El hilo no nació: al soltarse la clausura con su guarda, el contador de hilos bajó.
            .map_err(ErrorServidor::Hilo)?;
        Ok(ServidorHttp {
            compartido,
            aceptador: Mutex::new(Some(aceptador)),
        })
    }

    /// Puerto real en el que escucha.
    pub fn puerto(&self) -> u16 {
        self.compartido.local.port()
    }

    /// Foto de los contadores.
    pub fn contadores(&self) -> Contadores {
        let c = &self.compartido.contadores;
        Contadores {
            aceptadas: c.aceptadas.load(Ordering::SeqCst),
            rechazadas_por_tope: c.rechazadas_por_tope.load(Ordering::SeqCst),
            descartadas: c.descartadas.load(Ordering::SeqCst),
            peticiones: c.peticiones.load(Ordering::SeqCst),
            rechazadas: c.rechazadas.load(Ordering::SeqCst),
            plazos_vencidos: c.plazos_vencidos.load(Ordering::SeqCst),
            panicos: c.panicos.load(Ordering::SeqCst),
        }
    }

    /// Deja de aceptar, corta las conexiones vivas (también las persistentes ociosas, que sin esto
    /// retendrían el cierre indefinidamente) y espera, con tope, a que terminen sus hilos.
    /// Idempotente. Devuelve `false` si algún hilo (el aceptador incluido) seguía vivo al vencer el tope.
    pub fn cerrar(&self) -> bool {
        let c = &self.compartido;
        c.parando.store(true, Ordering::SeqCst);
        let limite = limite_tras(Instant::now(), c.limites.espera_cierre);
        let mut aceptador_parado = true;
        if let Some(aceptador) = bloquear(&self.aceptador).take() {
            // `accept` es bloqueante: una conexión propia lo despierta para que vea la bandera.
            // Una sola conexión de despertar que fallase (puerto saturado, ráfaga de rechazos)
            // dejaba el `join` esperando para siempre y colgaba el cierre del demonio: se
            // reintenta hasta que el hilo termina o vence el mismo tope del cierre.
            while !aceptador.is_finished() && Instant::now() < limite {
                let _ = TcpStream::connect_timeout(&c.local, Duration::from_secs(1));
                std::thread::sleep(Duration::from_millis(5));
            }
            if aceptador.is_finished() {
                let _ = aceptador.join();
            } else {
                // Sin despertar a tiempo: el hilo se deja suelto en vez de colgar el cierre.
                aceptador_parado = false;
            }
        }
        cortar_todas(c);
        while c.hilos.load(Ordering::SeqCst) > 0 {
            if Instant::now() >= limite {
                return false;
            }
            // Un hilo puede haberse registrado justo antes de la bandera: se vuelve a cortar.
            cortar_todas(c);
            std::thread::sleep(Duration::from_millis(5));
        }
        aceptador_parado
    }
}

impl Drop for ServidorHttp {
    fn drop(&mut self) {
        self.cerrar();
    }
}

fn cortar_todas(c: &Compartido) {
    for socket in bloquear(&c.vivas).values() {
        // Un socket que ya no existe falla aquí sin consecuencias.
        let _ = socket.shutdown(Shutdown::Both);
    }
}

/// Bucle del hilo aceptador. Cada vuelta va dentro de [`panico::capturar`]: un pánico en `admitir`
/// (por ejemplo en el `suceso` del manejador) mataba el hilo y dejaba el servidor vivo pero sordo
/// (D-710). Se cuenta, se avisa y se sigue; el [`Freno`] impide girar en vacío si se repite.
fn bucle_de_aceptacion(c: &Arc<Compartido>, oyente: &TcpListener) {
    let mut freno = Freno::nuevo();
    let mut siguiente_id = 0u64;
    loop {
        match panico::capturar(|| una_vuelta(c, oyente, &mut freno, &mut siguiente_id)) {
            Ok(true) => {}
            Ok(false) => return,
            Err(mensaje) => {
                if c.parando.load(Ordering::SeqCst) {
                    return;
                }
                c.contadores.panicos.fetch_add(1, Ordering::SeqCst);
                // El aviso va también en un `catch` propio: el manejador es código ajeno.
                let _ = panico::capturar(|| {
                    c.manejador.suceso(&Suceso::AceptadorEnPanico { mensaje });
                });
                std::thread::sleep(freno.fallar());
            }
        }
    }
}

/// Una aceptación. `false` = el servidor se cierra y el hilo debe terminar. El freno solo se
/// reinicia TRAS admitir, para que un pánico en cada conexión escale la espera.
fn una_vuelta(
    c: &Arc<Compartido>,
    oyente: &TcpListener,
    freno: &mut Freno,
    siguiente_id: &mut u64,
) -> bool {
    match oyente.accept() {
        Ok((socket, _)) => {
            if c.parando.load(Ordering::SeqCst) {
                return false;
            }
            // Identificador local al hilo; saturado por si algún día diera la vuelta (no repite).
            *siguiente_id = siguiente_id.saturating_add(1);
            admitir(c, socket, *siguiente_id);
            freno.reiniciar();
            true
        }
        Err(e) => {
            if c.parando.load(Ordering::SeqCst) {
                return false;
            }
            if freno.es_primero() {
                c.manejador.suceso(&Suceso::FalloAlAceptar {
                    error: e.to_string(),
                });
            }
            std::thread::sleep(freno.fallar());
            true
        }
    }
}

fn admitir(c: &Arc<Compartido>, socket: TcpStream, id: u64) {
    let clon = match socket.try_clone() {
        Ok(clon) => clon,
        Err(e) => {
            descartar(c, format!("no se pudo duplicar el socket: {e}"));
            return;
        }
    };
    {
        let mut vivas = bloquear(&c.vivas);
        if vivas.len() >= c.limites.max_conexiones {
            drop(vivas);
            c.contadores
                .rechazadas_por_tope
                .fetch_add(1, Ordering::SeqCst);
            c.manejador.suceso(&Suceso::RechazadaPorTope {
                tope: c.limites.max_conexiones,
            });
            let _ = socket.shutdown(Shutdown::Both);
            return;
        }
        vivas.insert(id, clon);
    }
    c.contadores.aceptadas.fetch_add(1, Ordering::SeqCst);
    c.hilos.fetch_add(1, Ordering::SeqCst);
    let guarda = GuardaHilo {
        compartido: Arc::clone(c),
        conexion: Some(id),
    };
    let para_hilo = Arc::clone(c);
    let lanzado = std::thread::Builder::new()
        .name("engram-http-conexion".to_string())
        .spawn(move || {
            let _guarda = guarda;
            // La cima del hilo captura (rust.md B.6, auditoría 09/12, M7-03): antes solo se
            // capturaba `atender`, y un pánico en el resto (lectura, escritura, el aviso del
            // manejador) mataba el hilo sin contarlo. El socket se cierra al desenrollar.
            if let Err(mensaje) = panico::capturar(|| servir_conexion(&para_hilo, socket)) {
                para_hilo.contadores.panicos.fetch_add(1, Ordering::SeqCst);
                // El aviso va en su propia captura: el manejador es código ajeno, y un segundo
                // pánico aquí ya no tiene a quién avisar (queda contado arriba).
                let _ = panico::capturar(|| {
                    para_hilo
                        .manejador
                        .suceso(&Suceso::ConexionEnPanico { mensaje });
                });
            }
        });
    if let Err(e) = lanzado {
        // El hilo no nació: al soltarse la clausura, su guarda dio de baja la conexión y bajó el
        // contador de hilos.
        c.contadores.descartadas.fetch_add(1, Ordering::SeqCst);
        c.manejador.suceso(&Suceso::FalloAlCrearHilo {
            error: e.to_string(),
        });
    }
}

/// Cuenta y avisa de una conexión que se descarta sin atenderla. Antes esos caminos volvían en
/// silencio (auditoría 09/12, M7-06): una conexión que el cliente veía cerrarse sin respuesta no
/// dejaba rastro en ningún sitio (rust.md B.4).
fn descartar(c: &Compartido, motivo: String) {
    c.contadores.descartadas.fetch_add(1, Ordering::SeqCst);
    c.manejador.suceso(&Suceso::ConexionDescartada { motivo });
}

/// El hilo de UNA conexión: lee peticiones una tras otra hasta que el cliente cierra, pide
/// cerrar, vence un plazo, falla algo o se cierra el servidor.
fn servir_conexion(c: &Compartido, socket: TcpStream) {
    let l = &c.limites;
    let remoto = match socket.peer_addr() {
        Ok(remoto) => remoto,
        Err(e) => {
            descartar(c, format!("no se pudo leer la dirección del cliente: {e}"));
            return;
        }
    };
    // El plazo de escritura lo fija `escribir` antes de cada `write` (lo que quede del total).
    if let Err(e) = socket.set_read_timeout(Some(l.plazo_lectura)) {
        descartar(c, format!("no se pudo fijar el plazo de lectura: {e}"));
        return;
    }
    // Respuestas pequeñas y peticiones secuenciales: sin Nagle el navegador no espera 40 ms.
    let _ = socket.set_nodelay(true);
    let contexto = ContextoConexion {
        remoto,
        local: c.local,
    };
    let mut lector = Lector::nuevo(socket, None);
    for atendidas in 0..l.max_peticiones {
        if c.parando.load(Ordering::SeqCst) {
            break;
        }
        // Espera ociosa SIN consumir.
        if lector.pendiente().is_empty() {
            let espera = if atendidas == 0 {
                l.espera_primera_peticion
            } else {
                l.inactividad
            };
            if !esperar_con_vigilancia(c, &mut lector, limite_tras(Instant::now(), espera)) {
                break;
            }
        }

        lector.fijar_plazo_total(Some(limite_tras(Instant::now(), l.plazo_peticion)));
        let peticion = match leer_peticion(&mut lector, &l.peticion) {
            Ok(p) => p,
            Err(ErrorPeticion::Cerrada) => break,
            Err(e) => {
                contar_fallo(c, &e);
                if let Some(r) = e.respuesta() {
                    // Tras un fallo de lectura la frontera de la siguiente petición es incierta.
                    // Si tampoco sale, `escribir` ya lo contó y la conexión se cierra igual.
                    let _ = escribir(c, &mut lector, &r.serializar(false, false));
                    // Cerrar con parte de la petición sin leer (un cuerpo desbordado) haría que el
                    // sistema reiniciara la conexión y el cliente perdiera esta respuesta de error.
                    despedir(lector.flujo());
                }
                break;
            }
        };
        c.contadores.peticiones.fetch_add(1, Ordering::SeqCst);
        let respuesta = atender_protegido(c, &contexto, &peticion);
        let viva = peticion.persistente
            && !c.parando.load(Ordering::SeqCst)
            && atendidas + 1 < l.max_peticiones;
        let sin_cuerpo = matches!(&peticion.metodo, MetodoHttp::Otro(n) if n == "HEAD");
        if escribir(c, &mut lector, &respuesta.serializar(viva, sin_cuerpo)).is_err() || !viva {
            break;
        }
    }
    let _ = lector.flujo().shutdown(Shutdown::Both);
}

/// Despide al cliente tras un error de lectura: cierra solo el sentido de escritura (el cliente
/// lee la respuesta y ve el fin) y descarta con cotas lo que aún enviaba ([`vaciar_acotado`]).
fn despedir(flujo: &mut TcpStream) {
    // Un socket ya roto no se puede despedir; el cierre completo sigue a esto.
    let _ = flujo.shutdown(Shutdown::Write);
    let limite = limite_tras(Instant::now(), PLAZO_DE_VACIADO);
    vaciar_acotado(
        |buffer, espera| {
            flujo.set_read_timeout(Some(espera)).ok()?;
            flujo.read(buffer).ok()
        },
        TOPE_DE_VACIADO,
        limite,
    );
}

/// Llama al manejador capturando su pánico: la petición recibe `500`, se cuenta y se avisa.
fn atender_protegido(
    c: &Compartido,
    contexto: &ContextoConexion,
    peticion: &PeticionHttp,
) -> RespuestaHttp {
    match panico::capturar(|| c.manejador.atender(contexto, peticion)) {
        Ok(r) => r,
        Err(mensaje) => {
            c.contadores.panicos.fetch_add(1, Ordering::SeqCst);
            c.manejador.suceso(&Suceso::ManejadorEnPanico { mensaje });
            RespuestaHttp::texto(500, "Error interno del servidor.")
        }
    }
}

fn contar_fallo(c: &Compartido, e: &ErrorPeticion) {
    let contador = match e {
        ErrorPeticion::PlazoVencido => &c.contadores.plazos_vencidos,
        ErrorPeticion::Malformada(_)
        | ErrorPeticion::UriDemasiadoLarga
        | ErrorPeticion::CabecerasDemasiadoGrandes
        | ErrorPeticion::VersionNoSoportada
        | ErrorPeticion::CodificacionNoSoportada
        | ErrorPeticion::CuerpoDemasiadoGrande { .. } => &c.contadores.rechazadas,
        // El cliente se fue o el socket falló: no hay petición que contar como rechazada.
        ErrorPeticion::Cerrada | ErrorPeticion::Interrumpida | ErrorPeticion::Io(_) => return,
    };
    contador.fetch_add(1, Ordering::SeqCst);
}

/// Escribe una respuesta entera antes de [`LimitesServidor::plazo_total_escritura`]; cada `write`
/// espera como mucho [`LimitesServidor::plazo_escritura`] o lo que quede del total. Un plazo
/// vencido se cuenta: un cliente que deja de leer no desaparece sin rastro.
fn escribir(c: &Compartido, lector: &mut Lector<TcpStream>, bytes: &[u8]) -> std::io::Result<()> {
    let l = &c.limites;
    let limite = limite_tras(Instant::now(), l.plazo_total_escritura);
    let escrito = escribir_antes_de(lector.flujo(), bytes, limite, |s, queda| {
        s.set_write_timeout(Some(queda.min(l.plazo_escritura)))
    });
    if let Err(e) = &escrito {
        if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) {
            c.contadores.plazos_vencidos.fetch_add(1, Ordering::SeqCst);
        }
    }
    escrito
}

/// Cada cuánto la espera ociosa mira si se cerró el servidor.
const TICK_DE_CIERRE: Duration = Duration::from_millis(250);

/// Espera datos hasta `limite` en tramos cortos, mirando entre tramo y tramo si el servidor se
/// cierra. Por qué no una sola espera larga: el corte del socket desde otro hilo (`shutdown`) no
/// despierta de forma fiable una espera por `poll` en todas las plataformas, y sin los tramos el
/// cierre esperaría a la inactividad entera de cada conexión persistente ociosa.
///
/// Devuelve `true` si hay algo que leer; `false` si venció el plazo, se cierra el servidor o el
/// socket falló.
fn esperar_con_vigilancia(c: &Compartido, lector: &mut Lector<TcpStream>, limite: Instant) -> bool {
    // Cota: cada vuelta consume un tramo del plazo; al vencer `limite` sale.
    loop {
        if c.parando.load(Ordering::SeqCst) {
            return false;
        }
        let ahora = Instant::now();
        if ahora >= limite {
            return false;
        }
        match lector
            .flujo()
            .esperar_datos(limite.min(ahora + TICK_DE_CIERRE))
        {
            Ok(true) => return true,
            Ok(false) => {}
            Err(_) => return false,
        }
    }
}
