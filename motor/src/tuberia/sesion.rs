//! Una conexión autenticada con el demonio: saludo, mapa de llamadas pendientes por
//! `id` y el hilo lector que reparte lo que llega.
//!
//! Una [`Sesion`] vive lo que dura UNA conexión. Si cae, el [`super::cliente::Cliente`]
//! crea otra; la sesión caída rechaza todo lo que llevaba en vuelo en el acto (con
//! `conexion_caida`: entrega ambigua), nunca lo deja esperando hasta su tiempo máximo.
//!
//! Concurrencia: cualquier hilo puede llamar a [`Sesion::llamar`] a la vez. Cada
//! llamada registra su `id` y un canal propio de un solo mensaje en el mapa de
//! pendientes, escribe su línea (las escrituras se serializan en el transporte) y
//! espera en SU canal; un único hilo lector lee, parte en líneas y entrega cada
//! respuesta al canal de su `id`. Las respuestas pueden llegar desordenadas: se
//! correlan por `id`, nunca por orden.
//!
//! Colas (rust.md B.3, auditoría 09/12, M9-14): la respuesta de cada llamada viaja por un canal
//! de capacidad 1 (un `id` recibe UNA respuesta: se saca del mapa al entregarla), y los avisos por
//! la cola acotada que da quien crea la sesión ([`CAPACIDAD_DE_AVISOS`]); si está llena, el aviso
//! se descarta y se cuenta en [`avisos_descartados`]. El hilo lector nunca se bloquea entregando.
//!
//! Puerta pública: [`Sesion`], [`Aviso`], [`TipoCliente`], [`CAPACIDAD_DE_AVISOS`],
//! [`avisos_descartados`].

use super::marco::{codificar_linea, decodificar_linea, LectorLineas};
use super::saludo::{
    interpretar_server_hello, mensaje_auth, nuevo_nonce, prueba_cliente, verificar_resultado_auth,
};
use super::transporte::Conexion;
use crate::error::ErrorTuberia;
use crate::json::{Objeto, Valor};
use crate::panico;
use crate::plazos::limite_tras;
use crate::sincro::bloquear;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Quién se conecta (campo `client` del saludo, contrato §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoCliente {
    /// Servidor MCP.
    Mcp,
    /// Hook de un IDE.
    Hook,
    /// Consola (`engram ...`).
    Cli,
}

impl TipoCliente {
    /// Texto que viaja en el saludo.
    pub fn como_texto(self) -> &'static str {
        match self {
            TipoCliente::Mcp => "mcp",
            TipoCliente::Hook => "hook",
            TipoCliente::Cli => "cli",
        }
    }
}

/// Lo que el cliente recibe sin haberlo pedido.
#[derive(Debug, Clone, PartialEq)]
pub enum Aviso {
    /// Mensaje empujado por el demonio (objeto con `method` y sin `id`, contrato §2),
    /// p. ej. `oido.toque` con `{texto, pendingId}`.
    Empuje {
        /// Nombre del método empujado.
        metodo: String,
        /// Parámetros tal cual llegaron (`Nulo` si no traía).
        params: Valor,
    },
    /// La conexión murió sin que el cliente la cerrara a propósito: quien vive de los
    /// empujes (el oído de una sesión) debe reconectar o terminar.
    Caida,
}

type Respuesta = Result<Valor, ErrorTuberia>;

/// Capacidad de la cola de avisos de un cliente. Quien la toma la vacía según llegan (el oído se
/// va con el primer toque; el vigilante del servidor MCP solo atiende caídas), así que solo se
/// llena cuando nadie tomó el receptor: entonces nadie espera esos avisos y descartarlos no pierde
/// nada. El tope evita que un cliente que nunca los toma los acumule sin fin.
pub const CAPACIDAD_DE_AVISOS: usize = 16;

/// Avisos descartados en este proceso por cola llena (ver [`CAPACIDAD_DE_AVISOS`]).
static AVISOS_DESCARTADOS: AtomicU64 = AtomicU64::new(0);

/// Avisos (empujes o caídas) descartados en este proceso porque su cola estaba llena o sin
/// receptor.
pub fn avisos_descartados() -> u64 {
    AVISOS_DESCARTADOS.load(Ordering::Relaxed)
}

/// Entrega un aviso sin bloquear al hilo lector; si no cabe o nadie escucha, lo cuenta.
fn avisar(avisos: &SyncSender<Aviso>, aviso: Aviso) {
    match avisos.try_send(aviso) {
        Ok(()) => {}
        Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => {
            AVISOS_DESCARTADOS.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Llamadas en vuelo. `viva` y el mapa comparten cerrojo a propósito: así registrar
/// una llamada y declarar muerta la sesión no pueden cruzarse (una llamada registrada
/// tras el vaciado quedaría esperando para siempre una respuesta que no llegará).
struct Pendientes {
    viva: bool,
    mapa: HashMap<u64, SyncSender<Respuesta>>,
}

/// Conexión autenticada.
pub struct Sesion {
    conexion: Arc<Conexion>,
    pendientes: Mutex<Pendientes>,
    siguiente_id: AtomicU64,
    /// Cierre voluntario en curso: lo pendiente falla con `sin_conexion`, no `conexion_caida`.
    cerrando: AtomicBool,
    lector: Mutex<Option<JoinHandle<()>>>,
    version: Option<String>,
    proto: Option<u64>,
}

fn milis(d: Duration) -> u128 {
    d.as_millis()
}

/// Lee hasta tener una línea con contenido o agotar `limite`.
fn leer_mensaje(
    conexion: &Conexion,
    lector: &mut LectorLineas,
    buffer: &mut [u8],
    limite: Instant,
    que: &str,
    presupuesto: Duration,
) -> Result<Valor, ErrorTuberia> {
    loop {
        while let Some(linea) = lector.siguiente()? {
            if let Some(valor) = decodificar_linea(&linea)? {
                return Ok(valor);
            }
        }
        match conexion.leer(buffer, Some(limite)) {
            Ok(0) => {
                return Err(ErrorTuberia::ConexionCaida(format!(
                    "la conexión se cerró esperando {que}"
                )))
            }
            Ok(n) => lector.empujar(&buffer[..n]),
            Err(ErrorTuberia::Timeout(_)) => {
                return Err(ErrorTuberia::Timeout(format!(
                    "timeout esperando {que} ({} ms)",
                    milis(presupuesto)
                )))
            }
            Err(e) => return Err(e),
        }
    }
}

impl Sesion {
    /// Ejecuta el saludo mutuo sobre `conexion` y, si sale bien, arranca el hilo lector.
    ///
    /// El cliente NO envía nada que no sea el `auth` hasta haber verificado el
    /// `proof_s` del servidor: un impostor del extremo no cosecha ninguna petición.
    /// `presupuesto` acota el saludo entero (contrato §6.1: 1 s). Los empujes y la
    /// caída llegan por `avisos`, sin bloquear nunca al lector (ver [`CAPACIDAD_DE_AVISOS`]).
    ///
    /// # Errors
    ///
    /// `unauthorized` (token o prueba inválidos), `proto_incompatible`, `timeout` o
    /// `conexion_caida`. La conexión se cierra si falla.
    pub fn establecer(
        conexion: Conexion,
        token: &str,
        tipo: TipoCliente,
        presupuesto: Duration,
        avisos: SyncSender<Aviso>,
    ) -> Result<Arc<Self>, ErrorTuberia> {
        let conexion = Arc::new(conexion);
        match Self::saludar(&conexion, token, tipo, presupuesto) {
            Err(e) => {
                conexion.cerrar();
                Err(e)
            }
            Ok((hello, lector)) => {
                let sesion = Arc::new(Self {
                    conexion,
                    pendientes: Mutex::new(Pendientes {
                        viva: true,
                        mapa: HashMap::new(),
                    }),
                    // Un `id` creciente POR CONEXIÓN; el 0 queda reservado al saludo.
                    siguiente_id: AtomicU64::new(1),
                    cerrando: AtomicBool::new(false),
                    lector: Mutex::new(None),
                    version: hello.version,
                    proto: hello.proto,
                });
                let para_hilo = Arc::clone(&sesion);
                let hilo = std::thread::Builder::new()
                    .name("engram-tuberia-lector".to_string())
                    .spawn(move || {
                        // La cima del hilo captura (rust.md B.6, auditoría 09/12, M9-02): sin
                        // esto, un pánico se saltaba `terminar`, la sesión seguía `viva` sin
                        // lector, el cliente la reutilizaba y cada llamada esperaba su plazo
                        // entero. Capturado, se declara caída y lo pendiente falla en el acto.
                        let leido = panico::capturar(|| para_hilo.bucle_lectura(lector, &avisos));
                        if let Err(causa) = leido {
                            para_hilo.terminar(
                                ErrorTuberia::ConexionCaida(format!(
                                    "el lector de la conexión cayó por un pánico: {causa}"
                                )),
                                &avisos,
                            );
                        }
                    })
                    .map_err(|e| {
                        sesion.conexion.cerrar();
                        ErrorTuberia::Internal(format!("no se pudo crear el hilo lector: {e}"))
                    })?;
                *bloquear(&sesion.lector) = Some(hilo);
                Ok(sesion)
            }
        }
    }

    fn saludar(
        conexion: &Conexion,
        token: &str,
        tipo: TipoCliente,
        presupuesto: Duration,
    ) -> Result<(super::saludo::SaludoServidor, LectorLineas), ErrorTuberia> {
        let limite = limite_tras(Instant::now(), presupuesto);
        let mut lector = LectorLineas::new();
        let mut buffer = vec![0u8; 64 * 1024];

        // 1) El servidor saluda primero (§3.2).
        let hello_msg = leer_mensaje(
            conexion,
            &mut lector,
            &mut buffer,
            limite,
            "server_hello",
            presupuesto,
        )?;
        let hello = interpretar_server_hello(&hello_msg)?;

        // 2) `auth` con nonce propio y `proof_c`; el token NO viaja (§3.3).
        let nonce_c = nuevo_nonce()?;
        let proof_c = prueba_cliente(token, &hello.nonce_s, &nonce_c);
        let linea = codificar_linea(&mensaje_auth(
            &nonce_c,
            tipo.como_texto(),
            std::process::id(),
            &proof_c,
        ))?;
        conexion
            .escribir(&linea, Some(limite))
            .map_err(|e| match e {
                ErrorTuberia::Timeout(_) => ErrorTuberia::Timeout(format!(
                    "timeout enviando el auth ({} ms)",
                    milis(presupuesto)
                )),
                otro => ErrorTuberia::ConexionCaida(format!(
                    "no pude enviar el auth: {}",
                    otro.mensaje()
                )),
            })?;

        // 3) Resultado del `auth` y verificación de `proof_s` ANTES de dar la conexión por usable.
        let resp = leer_mensaje(
            conexion,
            &mut lector,
            &mut buffer,
            limite,
            "result del auth",
            presupuesto,
        )?;
        verificar_resultado_auth(&resp, token, &hello.nonce_s, &nonce_c)?;
        Ok((hello, lector))
    }

    /// Versión del demonio declarada en el saludo.
    pub fn version(&self) -> Option<&str> {
        self.version.as_deref()
    }

    /// `proto` declarado en el saludo.
    pub fn proto(&self) -> Option<u64> {
        self.proto
    }

    /// Cierto mientras la conexión está viva.
    pub fn viva(&self) -> bool {
        bloquear(&self.pendientes).viva
    }

    /// Una única tentativa de llamada `metodo(params) -> result` con correlación por
    /// `id` y tiempo máximo; sin reintentos (esa política es del cliente).
    ///
    /// # Errors
    ///
    /// `sin_conexion` si la sesión ya no está viva o la línea no salió entera (el demonio NO
    /// ejecutó nada: reintentable); `timeout`; `conexion_caida` si murió con la llamada en vuelo; o
    /// el código remoto de la respuesta.
    pub fn llamar(&self, metodo: &str, params: &Valor, tiempo: Duration) -> Respuesta {
        self.llamar_notificando(metodo, params, tiempo, &|| {})
    }

    /// Como [`Sesion::llamar`] pero avisando con `enviada` en cuanto la petición ha salido
    /// ENTERA por la conexión (antes de esperar la respuesta). Existe para quien necesita
    /// conservar el orden de envío de peticiones lanzadas desde hilos distintos (el servidor
    /// MCP): el aviso marca el momento en que ya puede enviar la siguiente. No se llama si
    /// la petición no llegó a salir.
    ///
    /// # Errors
    ///
    /// Los de [`Sesion::llamar`].
    pub fn llamar_notificando(
        &self,
        metodo: &str,
        params: &Valor,
        tiempo: Duration,
        enviada: &dyn Fn(),
    ) -> Respuesta {
        let limite = limite_tras(Instant::now(), tiempo);
        let id = self.siguiente_id.fetch_add(1, Ordering::SeqCst);
        // Capacidad 1: el `id` recibe una sola respuesta y el lector la entrega sin bloquearse.
        let (tx, rx) = sync_channel(1);
        {
            let mut p = bloquear(&self.pendientes);
            if !p.viva {
                return Err(ErrorTuberia::SinConexion(
                    "no hay conexión viva con el daemon".to_string(),
                ));
            }
            p.mapa.insert(id, tx);
        }

        let mensaje = Valor::Objeto(Objeto::desde_pares(vec![
            ("id".to_string(), Valor::Numero(id as f64)),
            ("method".to_string(), Valor::Texto(metodo.to_string())),
            ("params".to_string(), params.clone()),
        ]));
        let linea = match codificar_linea(&mensaje) {
            Ok(l) => l,
            Err(e) => {
                self.olvidar(id);
                return Err(e);
            }
        };
        if let Err(e) = self.conexion.escribir(&linea, Some(limite)) {
            self.olvidar(id);
            // Una escritura incompleta deja el marco a medias: el servidor no podrá
            // interpretar nada más de esta conexión, así que se descarta ya. Las demás
            // llamadas en vuelo fallan por la vía normal del lector.
            self.conexion.cerrar();
            return Err(match e {
                ErrorTuberia::Timeout(_) => {
                    ErrorTuberia::Timeout(format!("timeout de {} ms en {metodo}", milis(tiempo)))
                }
                otro => otro,
            });
        }

        enviada();
        match rx.recv_timeout(limite.saturating_duration_since(Instant::now())) {
            Ok(r) => r,
            Err(RecvTimeoutError::Timeout) => {
                self.olvidar(id);
                Err(ErrorTuberia::Timeout(format!(
                    "timeout de {} ms en {metodo}",
                    milis(tiempo)
                )))
            }
            Err(RecvTimeoutError::Disconnected) => Err(ErrorTuberia::ConexionCaida(
                "la conexión con el daemon se cerró".to_string(),
            )),
        }
    }

    fn olvidar(&self, id: u64) {
        bloquear(&self.pendientes).mapa.remove(&id);
    }

    /// Cierre voluntario: lo pendiente falla con `sin_conexion`, no se avisa de caída
    /// y se espera al hilo lector para no dejar hilos huérfanos. Idempotente.
    pub fn cerrar(&self) {
        self.cerrando.store(true, Ordering::SeqCst);
        self.conexion.cerrar();
        let hilo = bloquear(&self.lector).take();
        if let Some(h) = hilo {
            // Si el hilo lector es quien llama (no ocurre) o ya terminó, `join` vuelve sin más.
            let _ = h.join();
        }
    }

    /// Cuerpo del hilo lector: reparte respuestas y empujes hasta que la conexión termina.
    fn bucle_lectura(&self, mut lector: LectorLineas, avisos: &SyncSender<Aviso>) {
        let mut buffer = vec![0u8; 64 * 1024];
        let motivo = 'lectura: loop {
            loop {
                match lector.siguiente() {
                    Ok(Some(linea)) => match decodificar_linea(&linea) {
                        Ok(Some(valor)) => self.entregar(valor, avisos),
                        Ok(None) => {}
                        // Línea no-JSON: el demonio nunca la emite, el canal está roto.
                        Err(e) => break 'lectura e,
                    },
                    Ok(None) => break,
                    Err(e) => break 'lectura e,
                }
            }
            match self.conexion.leer(&mut buffer, None) {
                Ok(0) => {
                    break ErrorTuberia::ConexionCaida(
                        "la conexión con el daemon se cerró".to_string(),
                    )
                }
                Ok(n) => lector.empujar(&buffer[..n]),
                Err(e) => break e,
            }
        };
        self.terminar(motivo, avisos);
    }

    /// Reparte un mensaje: empuje sin `id` o respuesta correlada por `id`.
    fn entregar(&self, msg: Valor, avisos: &SyncSender<Aviso>) {
        let id = msg.campo("id");
        // Empuje (§2): `method` y sin `id`. Nunca se confunde con una respuesta.
        if id.is_none() {
            if let Some(metodo) = msg.campo("method").and_then(Valor::como_texto) {
                // Sin receptor o con la cola llena (quien no espera empujes) se descarta, como en
                // Node, y se cuenta.
                avisar(
                    avisos,
                    Aviso::Empuje {
                        metodo: metodo.to_string(),
                        params: msg.campo("params").cloned().unwrap_or(Valor::Nulo),
                    },
                );
            }
            return;
        }
        // Id 0 (saludo) o sin dueño (llamada ya vencida): se descarta.
        let clave = match id.and_then(Valor::como_numero) {
            Some(n) if n >= 1.0 && crate::compat_js::es_entero_js(n) && n < u64::MAX as f64 => {
                n as u64
            }
            _ => return,
        };
        let Some(tx) = bloquear(&self.pendientes).mapa.remove(&clave) else {
            return;
        };
        let respuesta = match msg.campo("error").filter(|e| !e.es_nulo()) {
            Some(e) => {
                let codigo = e
                    .campo("code")
                    .and_then(Valor::como_texto)
                    .filter(|c| !c.is_empty())
                    .unwrap_or("internal");
                let mensaje = e
                    .campo("message")
                    .and_then(Valor::como_texto)
                    .filter(|m| !m.is_empty())
                    .unwrap_or("error del daemon");
                Err(ErrorTuberia::desde_codigo(codigo, mensaje))
            }
            None => Ok(msg.campo("result").cloned().unwrap_or(Valor::Nulo)),
        };
        // El que esperaba pudo irse por tiempo: nadie recibe, no es un error. Nunca está lleno:
        // el `id` acaba de salir del mapa y solo se entrega una vez.
        let _ = tx.try_send(respuesta);
    }

    /// Declara muerta la sesión y rechaza a todos los pendientes en el mismo acto.
    fn terminar(&self, motivo: ErrorTuberia, avisos: &SyncSender<Aviso>) {
        let voluntario = self.cerrando.load(Ordering::SeqCst);
        // Un `sin_conexion` del transporte aquí viene de un descarte NUESTRO (p. ej. una
        // escritura incompleta) con otras llamadas ya enviadas: para ellas la entrega es
        // ambigua y debe contar como `conexion_caida`, nunca como reintentable, o una
        // mutación ya ejecutada podría repetirse.
        let error = match motivo {
            _ if voluntario => {
                ErrorTuberia::SinConexion("la conexión con el daemon se cerró".to_string())
            }
            ErrorTuberia::SinConexion(_) => {
                ErrorTuberia::ConexionCaida("la conexión con el daemon se descartó".to_string())
            }
            otro => otro,
        };
        // Se libera el transporte primero: así un escritor bloqueado en la conexión
        // muerta se despierta y nadie queda colgado esperando a un descriptor sin dueño.
        self.conexion.cerrar();
        let pendientes: Vec<SyncSender<Respuesta>> = {
            let mut p = bloquear(&self.pendientes);
            p.viva = false;
            p.mapa.drain().map(|(_, tx)| tx).collect()
        };
        for tx in pendientes {
            // Quien esperaba pudo irse por tiempo; y no está lleno, como en `entregar`.
            let _ = tx.try_send(Err(error.clone()));
        }
        if !voluntario {
            avisar(avisos, Aviso::Caida);
        }
    }
}
