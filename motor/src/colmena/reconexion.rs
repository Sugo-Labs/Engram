//! Máquina de reconexión del nodo-peer de la colmena (porte de la lógica de `HiveDaemon` de
//! `src/daemon/hive-daemon.js`, sin red, sin temporizadores y sin hilos).
//!
//! Por qué existe (evidencia 2026-07-09): el `hive listen` del CLI perdió su WebSocket y salió con
//! código 0 SIN reconectar, dejando el nodo fuera de la red sin que nadie se enterase. Un nodo-peer
//! tiene que estar SIEMPRE presente: ante cualquier caída reintenta con backoff exponencial y
//! jitter (arranca en 1 s, tope 60 s) y no se rinde nunca.
//!
//! Forma: una máquina de estados PURA. Quien la maneja (en el producto, el transporte de red)
//! le entrega [`Suceso`]s y ejecuta las [`Orden`]es que ella devuelve; la máquina no abre sockets, no
//! programa temporizadores ni lee el reloj. El azar del jitter se inyecta ([`Azar`]). Las causas de
//! cada transición, que son las del Node, están comentadas donde se aplican.
//!
//! Diálogo con el transporte: tras `Arrancar` (o `ReintentoVencido`) la máquina pide
//! `ResolverConexion`; responde `ConexionResuelta` o `ResolucionFallida`; luego `CrearNodo`
//! (`NodoCreado` o `CreacionFallida`); luego `Conectar` (`ConexionEstablecida` o `ConexionFallida`).
//! Un `Detener` NO anula lo que está en vuelo: la respuesta tardía se procesa y solo se descarta
//! lo que Node descartaba (`detenido`), porque algunos efectos (marcar revocado, cerrar el nodo
//! recién creado) tienen que ocurrir igual.
//!
//! Puerta pública: [`Reconexion`], [`Suceso`], [`Orden`], [`ConfigReconexion`], [`IdNodo`],
//! [`FalloDeResolucion`], [`DatosDeConexion`], [`EstadoDelSupervisor`] y [`REINTENTO_REVOCADO`].

use std::time::Duration;

use super::inyeccion::Azar;
use crate::almacen::estadisticas::Compartidas;
use crate::compat_js::redondear_js;
use crate::json::{numero_a_texto, Objeto, Valor};

/// Backoff inicial entre reintentos (contrato: «arranca ~1 s»).
const BACKOFF_BASE: Duration = Duration::from_millis(1_000);
/// Tope del backoff (contrato: «tope 60 s entre intentos»).
const BACKOFF_TOPE: Duration = Duration::from_millis(60_000);
/// Una conexión que dura MÁS que esto resetea el backoff (contrato).
const ESTABLE: Duration = Duration::from_millis(60_000);
/// Crecimiento exponencial del backoff entre fallos consecutivos.
const FACTOR_DEL_BACKOFF: f64 = 2.0;

/// Retardo FIJO del reintento tras un 403 (nodo «revocado» por el panel): 6 h.
///
/// Causa raíz: antes un 403 PARABA el bucle para siempre, pero puede ser una revocación real o un
/// 403 TRANSITORIO de la infraestructura delante del panel (desafío de un WAF, límite de ritmo,
/// proxy mal configurado, despliegue); en el segundo caso el nodo quedaba fuera hasta reiniciar el
/// proceso. Con un reintento cada seis horas se cubren los dos: si la revocación es real no se
/// martillea al panel (y el operador ve `revocado` en el estado); si fue un hipo, el nodo se cura
/// solo. Es fijo (sin jitter y sin crecer): constante, no una rampa.
pub const REINTENTO_REVOCADO: Duration = Duration::from_secs(6 * 60 * 60);

/// Tiempos de la máquina. Los de producción son los del contrato; las pruebas los acortan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigReconexion {
    /// Backoff inicial.
    pub base: Duration,
    /// Tope del backoff.
    pub tope: Duration,
    /// Cuánto debe aguantar una conexión para que el backoff vuelva a la base.
    pub estable: Duration,
}

impl Default for ConfigReconexion {
    fn default() -> Self {
        ConfigReconexion {
            base: BACKOFF_BASE,
            tope: BACKOFF_TOPE,
            estable: ESTABLE,
        }
    }
}

/// Identidad de un nodo creado. La máquina solo atiende el cierre del ACTUAL: un aviso tardío de un
/// nodo ya descartado (su `onClose` llega después de crear el siguiente) no debe disparar un
/// segundo reintento.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdNodo(pub u64);

/// Por qué no se pudo resolver la conexión (URL del bróker y carnet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FalloDeResolucion {
    /// El panel respondió 403: nodo dado de baja o 403 transitorio de la infraestructura.
    Revocada,
    /// Cualquier otro (panel o bróker caídos, sin URL...). Lleva el texto con el que Node pintaba
    /// el fallo (`e?.message || e`).
    Otro(String),
}

/// Lo que el transporte sabe del nodo recién conectado.
#[derive(Debug, Clone, PartialEq)]
pub struct DatosDeConexion {
    /// Id de peer que asignó el bróker.
    pub peer_id: Option<String>,
    /// Dueño (identidad del carnet).
    pub owner: Option<String>,
    /// ¿Está activa la cripto de peers? `None` si el nodo no lo informa. `Some(false)` es el modo
    /// legado (entregas sin firmar) y la máquina lo canta en el registro.
    pub cripto_de_peers: Option<bool>,
    /// Sparks que el nodo federa: `None` si no hay base que contar (pruebas de la máquina); un
    /// fallo del recuento NUNCA tumba la conexión ya establecida.
    pub federados: Option<Result<Compartidas, String>>,
}

/// Sucesos que el transporte entrega a la máquina.
#[derive(Debug, Clone, PartialEq)]
pub enum Suceso {
    /// Arrancar el supervisor. `activada` es el interruptor `ENGRAM_HIVE=1` (ver
    /// [`super::colmena_activada`]) y `hay_identidad` el gate barato de credencial local.
    Arrancar {
        /// ¿Está la colmena activada por entorno?
        activada: bool,
        /// ¿Hay credencial/identidad local del nodo?
        hay_identidad: bool,
    },
    /// Cierre limpio.
    Detener,
    /// Respuesta a `ResolverConexion`: hay URL del bróker y carnet.
    ConexionResuelta {
        /// URL del bróker.
        url_del_broker: String,
    },
    /// Respuesta a `ResolverConexion`: falló.
    ResolucionFallida(FalloDeResolucion),
    /// Respuesta a `CrearNodo`.
    NodoCreado(IdNodo),
    /// Respuesta a `CrearNodo`: falló. Lleva el texto del error.
    CreacionFallida(String),
    /// Respuesta a `Conectar`: el nodo está en la colmena.
    ConexionEstablecida(DatosDeConexion),
    /// Respuesta a `Conectar`: falló. Lleva el texto del error.
    ConexionFallida(String),
    /// El nodo avisó de que su WebSocket se cerró.
    NodoCerrado(IdNodo),
    /// Venció el temporizador de reintento programado con [`Orden::ProgramarReintento`].
    ReintentoVencido,
    /// Venció el temporizador programado con [`Orden::ProgramarEstabilidad`].
    EstabilidadVencida,
}

/// Órdenes que la máquina da al transporte, en el orden en que hay que ejecutarlas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Orden {
    /// Una línea para el registro del demonio.
    Registrar(String),
    /// Resolver URL del bróker y carnet (renovado si toca).
    ResolverConexion,
    /// Crear el nodo con la base del núcleo y el gancho de cierre.
    CrearNodo,
    /// Hacer `connect()` del nodo creado.
    Conectar,
    /// Cerrar ese nodo (mejor esfuerzo, sin esperar el resultado).
    CerrarNodo(IdNodo),
    /// Programar el reintento dentro de este plazo. Si hubiera otro, ya estaría cancelado.
    ProgramarReintento(Duration),
    /// Cancelar el temporizador de reintento pendiente.
    CancelarReintento,
    /// Programar el aviso de estabilidad dentro de este plazo.
    ProgramarEstabilidad(Duration),
    /// Cancelar el temporizador de estabilidad.
    CancelarEstabilidad,
}

/// Qué respuesta del transporte espera la máquina.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fase {
    Quieta,
    Resolviendo,
    Creando,
    Conectando,
}

/// Instantánea para el bloque `hive` de `admin.status`: los campos opcionales solo aparecen cuando
/// aplican. El estado del carnet lo aporta el nodo y se añade al serializar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EstadoDelSupervisor {
    /// Colmena activada (gate de entorno resuelto en `Arrancar`).
    pub activada: bool,
    /// Conectado al bróker.
    pub conectado: bool,
    /// Nodo marcado como revocado por el panel.
    pub revocado: bool,
    /// Peer id, si hay.
    pub peer_id: Option<String>,
    /// Dueño, si hay.
    pub owner: Option<String>,
    /// URL del bróker, si se resolvió.
    pub url_del_broker: Option<String>,
    /// Sparks que se federan ahora; `None` si desconectado o sin base.
    pub federados: Option<i64>,
    /// Plazo del reintento programado; solo se informa desconectado.
    pub reintento_en: Option<Duration>,
}

impl EstadoDelSupervisor {
    /// La forma JSON de Node (`status()`), con el orden de claves del original. `carnet` es el
    /// estado del carnet del nodo si lo hay (va tras `connected`, como en Node). Un texto vacío no
    /// se informa: en Node `if (this.#peerId)` es falso con la cadena vacía.
    pub fn a_json(&self, carnet: Option<Valor>) -> Valor {
        let mut o = Objeto::new();
        o.insertar("enabled", Valor::Booleano(self.activada));
        o.insertar("connected", Valor::Booleano(self.conectado));
        if let Some(c) = carnet {
            o.insertar("carnet", c);
        }
        if self.revocado {
            o.insertar("revocado", Valor::Booleano(true));
        }
        fn texto(t: &Option<String>) -> Option<&str> {
            t.as_deref().filter(|s| !s.is_empty())
        }
        if let Some(p) = texto(&self.peer_id) {
            o.insertar("peer_id", Valor::Texto(p.to_string()));
        }
        if let Some(p) = texto(&self.owner) {
            o.insertar("owner", Valor::Texto(p.to_string()));
        }
        if let Some(p) = texto(&self.url_del_broker) {
            o.insertar("broker_url", Valor::Texto(p.to_string()));
        }
        if let Some(n) = self.federados {
            o.insertar("federados", Valor::Numero(n as f64));
        }
        if let (false, Some(d)) = (self.conectado, self.reintento_en) {
            o.insertar("reintento_en_ms", Valor::Numero(d.as_millis() as f64));
        }
        Valor::Objeto(o)
    }
}

/// La máquina de reconexión.
#[derive(Debug, Clone)]
pub struct Reconexion {
    config: ConfigReconexion,
    fase: Fase,
    activada: bool,
    /// Cierre deliberado en curso: no se reprograman reintentos.
    detenido: bool,
    conectado: bool,
    revocado: bool,
    federados: Option<i64>,
    nodo: Option<IdNodo>,
    /// El nodo que se está conectando. Aparte de `nodo` porque `Detener` lo suelta mientras la
    /// conexión sigue en vuelo y la respuesta tardía tiene que poder cerrarlo igual (Node cerraba
    /// dos veces, la segunda con su variable local).
    conectando: Option<IdNodo>,
    peer_id: Option<String>,
    owner: Option<String>,
    url_del_broker: Option<String>,
    /// Plazo a usar en el PRÓXIMO reintento (crece con cada fallo).
    backoff: Duration,
    reintento_en: Option<Duration>,
    /// ¿Hay un temporizador de reintento programado? (la clave de la idempotencia)
    reintento_programado: bool,
    /// ¿Hay un temporizador de estabilidad programado? Sigue siendo `true` tras vencer, hasta que se
    /// cancele o se sustituya: es lo que hacía el handle de Node, y cancelar uno vencido es inocuo.
    estable_programado: bool,
    /// Sucesos que llegaron fuera de fase y se ignoraron (error del transporte, no de la máquina).
    sucesos_descartados: u64,
}

impl Reconexion {
    /// Máquina nueva, aún sin arrancar.
    pub fn nueva(config: ConfigReconexion) -> Reconexion {
        Reconexion {
            config,
            fase: Fase::Quieta,
            activada: false,
            detenido: false,
            conectado: false,
            revocado: false,
            federados: None,
            nodo: None,
            conectando: None,
            peer_id: None,
            owner: None,
            url_del_broker: None,
            backoff: config.base,
            reintento_en: None,
            reintento_programado: false,
            estable_programado: false,
            sucesos_descartados: 0,
        }
    }

    /// Sucesos ignorados por llegar fuera de fase: nada falla en silencio.
    pub fn sucesos_descartados(&self) -> u64 {
        self.sucesos_descartados
    }

    /// El estado observable (`status()`).
    pub fn estado(&self) -> EstadoDelSupervisor {
        EstadoDelSupervisor {
            activada: self.activada,
            conectado: self.conectado,
            revocado: self.revocado,
            peer_id: self.peer_id.clone(),
            owner: self.owner.clone(),
            url_del_broker: self.url_del_broker.clone(),
            federados: self.federados,
            reintento_en: self.reintento_en,
        }
    }

    /// Atiende un suceso y devuelve lo que el transporte debe hacer, en orden.
    pub fn manejar(&mut self, suceso: Suceso, azar: &mut dyn Azar) -> Vec<Orden> {
        let mut o = Vec::new();
        match suceso {
            Suceso::Arrancar {
                activada,
                hay_identidad,
            } => self.arrancar(activada, hay_identidad, &mut o),
            Suceso::Detener => self.detener(&mut o),
            Suceso::ConexionResuelta { url_del_broker } => {
                if self.en_fase(Fase::Resolviendo) {
                    self.conexion_resuelta(url_del_broker, &mut o);
                }
            }
            Suceso::ResolucionFallida(f) => {
                if self.en_fase(Fase::Resolviendo) {
                    self.resolucion_fallida(f, azar, &mut o);
                }
            }
            Suceso::NodoCreado(id) => {
                if self.en_fase(Fase::Creando) {
                    self.nodo = Some(id);
                    self.conectando = Some(id);
                    self.fase = Fase::Conectando;
                    o.push(Orden::Conectar);
                }
            }
            Suceso::CreacionFallida(mensaje) => {
                if self.en_fase(Fase::Creando) {
                    self.fase = Fase::Quieta;
                    o.push(Orden::Registrar(format!(
                        "[hive-daemon] no pude crear el nodo ({}); reprogramo.",
                        super::mensaje_de_error(&mensaje)
                    )));
                    self.programar_reintento(None, azar, &mut o);
                }
            }
            Suceso::ConexionEstablecida(datos) => {
                if self.en_fase(Fase::Conectando) {
                    self.conexion_establecida(datos, &mut o);
                }
            }
            Suceso::ConexionFallida(mensaje) => {
                if self.en_fase(Fase::Conectando) {
                    self.fase = Fase::Quieta;
                    // Fallo al conectar (bróker caído, `hello`/`welcome` sin respuesta): descartar
                    // el nodo ANTES de reprogramar, para que su aviso de cierre no dispare un
                    // segundo reintento.
                    o.push(Orden::Registrar(format!(
                        "[hive-daemon] connect falló ({}); reprogramo.",
                        super::mensaje_de_error(&mensaje)
                    )));
                    self.nodo = None;
                    if let Some(n) = self.conectando.take() {
                        o.push(Orden::CerrarNodo(n));
                    }
                    self.programar_reintento(None, azar, &mut o);
                }
            }
            Suceso::NodoCerrado(id) => self.nodo_cerrado(id, azar, &mut o),
            Suceso::ReintentoVencido => {
                self.reintento_programado = false;
                self.intentar(&mut o);
            }
            Suceso::EstabilidadVencida => {
                self.backoff = self.config.base;
                o.push(Orden::Registrar(
                    "[hive-daemon] conexión estable: backoff reseteado a la base.".to_string(),
                ));
            }
        }
        o
    }

    /// ¿Estamos esperando esa respuesta? Si no, se cuenta y se ignora.
    fn en_fase(&mut self, esperada: Fase) -> bool {
        if self.fase == esperada {
            true
        } else {
            self.sucesos_descartados = self.sucesos_descartados.saturating_add(1);
            false
        }
    }

    /// Gate doble del contrato: sin `ENGRAM_HIVE=1` es un no-op absoluto (cero conexiones
    /// salientes); con el gate activo pero sin identidad tampoco conecta y no reintenta, porque la
    /// credencial se siembra a mano (`hive join`), no por reloj.
    fn arrancar(&mut self, activada: bool, hay_identidad: bool, o: &mut Vec<Orden>) {
        if !activada {
            self.activada = false;
            o.push(Orden::Registrar("[hive-daemon] colmena desactivada (ENGRAM_HIVE != 1): no-op, cero conexiones salientes.".to_string()));
            return;
        }
        self.activada = true;
        if !hay_identidad {
            o.push(Orden::Registrar("[hive-daemon] colmena activada pero el nodo NO está dado de alta (ejecuta `hive join <clave>`): no conecto.".to_string()));
            return;
        }
        self.detenido = false;
        self.intentar(o);
    }

    /// Cierre limpio: marca el cierre deliberado (el aviso de cierre del nodo no reconecta),
    /// cancela los temporizadores y cierra el nodo. Idempotente.
    fn detener(&mut self, o: &mut Vec<Orden>) {
        self.detenido = true;
        if self.reintento_programado {
            o.push(Orden::CancelarReintento);
            self.reintento_programado = false;
        }
        if self.estable_programado {
            o.push(Orden::CancelarEstabilidad);
            self.estable_programado = false;
        }
        self.reintento_en = None;
        self.conectado = false;
        // Desconectado = no se federa nada.
        self.federados = None;
        let nodo = self.nodo.take();
        self.peer_id = None;
        self.owner = None;
        if let Some(n) = nodo {
            o.push(Orden::CerrarNodo(n));
        }
    }

    /// Un intento de conexión: pide resolver URL y carnet.
    fn intentar(&mut self, o: &mut Vec<Orden>) {
        if self.detenido {
            return;
        }
        self.reintento_en = None;
        self.fase = Fase::Resolviendo;
        o.push(Orden::ResolverConexion);
    }

    fn conexion_resuelta(&mut self, url: String, o: &mut Vec<Orden>) {
        if self.detenido {
            self.fase = Fase::Quieta;
            return;
        }
        self.url_del_broker = Some(url);
        self.fase = Fase::Creando;
        o.push(Orden::CrearNodo);
    }

    fn resolucion_fallida(
        &mut self,
        f: FalloDeResolucion,
        azar: &mut dyn Azar,
        o: &mut Vec<Orden>,
    ) {
        self.fase = Fase::Quieta;
        match f {
            FalloDeResolucion::Revocada => {
                // Un 403 marca el nodo REVOCADO pero NO para el bucle para siempre (ver
                // `REINTENTO_REVOCADO`); el resto de fallos siguen con el backoff incremental.
                self.revocado = true;
                self.conectado = false;
                o.push(Orden::Registrar("[hive-daemon] nodo REVOCADO por el panel: reintento espaciado cada 6 h por si el 403 fue transitorio; si es una revocación real, vuelve a darlo de alta con `hive join <clave>`.".to_string()));
                self.programar_reintento(Some(REINTENTO_REVOCADO), azar, o);
            }
            FalloDeResolucion::Otro(mensaje) => {
                o.push(Orden::Registrar(format!(
                    "[hive-daemon] no pude resolver la conexión ({}); reprogramo.",
                    super::mensaje_de_error(&mensaje)
                )));
                self.programar_reintento(None, azar, o);
            }
        }
    }

    fn conexion_establecida(&mut self, d: DatosDeConexion, o: &mut Vec<Orden>) {
        self.fase = Fase::Quieta;
        if self.detenido {
            // Se detuvo mientras conectaba: el nodo recién conectado se cierra sin adoptarlo.
            self.nodo = None;
            if let Some(n) = self.conectando.take() {
                o.push(Orden::CerrarNodo(n));
            }
            return;
        }
        self.conectando = None;
        self.conectado = true;
        // Una conexión correcta descarta cualquier revocación previa (re-alta).
        self.revocado = false;
        self.peer_id = d.peer_id;
        self.owner = d.owner;
        self.reintento_en = None;
        if self.reintento_programado {
            o.push(Orden::CancelarReintento);
            self.reintento_programado = false;
        }
        let o_texto = |t: &Option<String>| t.clone().unwrap_or_else(|| "null".to_string());
        o.push(Orden::Registrar(format!(
            "[hive-daemon] conectado como {} (peer {}) contra {}.",
            o_texto(&self.owner),
            o_texto(&self.peer_id),
            o_texto(&self.url_del_broker)
        )));
        // Un nodo 24/7 en modo legado (sin cripto de peers) debe cantar en el registro: la
        // seguridad apagada en silencio es la peor configuración.
        if d.cripto_de_peers == Some(false) {
            o.push(Orden::Registrar("[hive-daemon] AVISO: cripto de peers INACTIVA (modo legado, sin carnet del panel): las entregas P2P no van firmadas.".to_string()));
        }
        match d.federados {
            None => {}
            Some(Ok(c)) => {
                self.federados = Some(c.team);
                o.push(Orden::Registrar(format!(
                    "[hive-daemon] federando {} Sparks team/public de {} totales (respondibles mientras el nodo esté conectado).",
                    c.team, c.total
                )));
            }
            Some(Err(mensaje)) => o.push(Orden::Registrar(format!(
                "[hive-daemon] no pude contar los Sparks federados ({}); sigo conectado.",
                super::mensaje_de_error(&mensaje)
            ))),
        }
        // Estabilidad: si la conexión aguanta más que `estable`, el backoff vuelve a la base para
        // que la PRÓXIMA caída reintente desde ~1 s (una conexión sólida no arrastra la penalización
        // de una racha de fallos anterior).
        if self.estable_programado {
            o.push(Orden::CancelarEstabilidad);
        }
        o.push(Orden::ProgramarEstabilidad(self.config.estable));
        self.estable_programado = true;
    }

    /// Cierre del WebSocket del nodo. Ignora los avisos de nodos ya descartados y los cierres
    /// deliberados; una caída real marca desconexión y programa el reintento.
    fn nodo_cerrado(&mut self, id: IdNodo, azar: &mut dyn Azar, o: &mut Vec<Orden>) {
        if self.nodo != Some(id) || self.detenido {
            return;
        }
        self.conectado = false;
        self.federados = None;
        self.peer_id = None;
        self.owner = None;
        if self.estable_programado {
            o.push(Orden::CancelarEstabilidad);
            self.estable_programado = false;
        }
        self.nodo = None;
        o.push(Orden::Registrar(
            "[hive-daemon] desconectado del bróker; programo reconexión.".to_string(),
        ));
        self.programar_reintento(None, azar, o);
    }

    /// Programa el siguiente reintento. Sin plazo fijo usa el backoff actual con jitter y lo hace
    /// crecer (×2, con tope) para el siguiente; con plazo fijo ni hay jitter ni crece (la
    /// revocación quiere un ritmo constante). Idempotente: con un reintento ya en cola no encola
    /// otro.
    fn programar_reintento(
        &mut self,
        fijo: Option<Duration>,
        azar: &mut dyn Azar,
        o: &mut Vec<Orden>,
    ) {
        if self.detenido || self.reintento_programado {
            return;
        }
        let plazo = fijo.unwrap_or_else(|| self.con_jitter(self.backoff, azar));
        self.reintento_en = Some(plazo);
        o.push(Orden::Registrar(format!(
            "[hive-daemon] reintento en {} ms.",
            numero_a_texto(plazo.as_millis() as f64)
        )));
        o.push(Orden::ProgramarReintento(plazo));
        self.reintento_programado = true;
        if fijo.is_none() {
            // Auditoría 09/12, M2-10: `from_secs_f64` entra en pánico si el valor no cabe (un
            // `tope` enorme lo desbordaba); `escalar` satura y el tope se aplica ya en `Duration`.
            self.backoff =
                crate::plazos::escalar(self.backoff, FACTOR_DEL_BACKOFF).min(self.config.tope);
        }
    }

    /// Reparte el plazo en la banda `[base/2, base]` para desincronizar a muchos nodos que caigan a
    /// la vez (evita la estampida de reconexión contra el bróker).
    fn con_jitter(&self, base: Duration, azar: &mut dyn Azar) -> Duration {
        let ms = redondear_js(base.as_secs_f64() * 1000.0 * (0.5 + azar.unidad() * 0.5));
        Duration::from_millis(ms.max(0.0) as u64)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    struct AzarFijo(f64);
    impl Azar for AzarFijo {
        fn unidad(&mut self) -> f64 {
            self.0
        }
    }

    fn arrancada() -> (Reconexion, Vec<Orden>) {
        let mut m = Reconexion::nueva(ConfigReconexion::default());
        let o = m.manejar(
            Suceso::Arrancar {
                activada: true,
                hay_identidad: true,
            },
            &mut AzarFijo(0.0),
        );
        (m, o)
    }

    #[test]
    fn sin_gate_no_hace_nada() {
        let mut m = Reconexion::nueva(ConfigReconexion::default());
        let o = m.manejar(
            Suceso::Arrancar {
                activada: false,
                hay_identidad: true,
            },
            &mut AzarFijo(0.0),
        );
        assert_eq!(o.len(), 1);
        assert!(!m.estado().activada);
    }

    #[test]
    fn los_reintentos_crecen_x2_con_jitter_en_la_banda() {
        let (mut m, o) = arrancada();
        assert_eq!(o, vec![Orden::ResolverConexion]);
        let mut a = AzarFijo(1.0);
        let mut plazos = Vec::new();
        for _ in 0..3 {
            let o = m.manejar(
                Suceso::ResolucionFallida(FalloDeResolucion::Otro("x".into())),
                &mut a,
            );
            plazos.push(o.iter().find_map(|o| match o {
                Orden::ProgramarReintento(d) => Some(d.as_millis()),
                _ => None,
            }));
            m.manejar(Suceso::ReintentoVencido, &mut a);
        }
        assert_eq!(plazos, vec![Some(1000), Some(2000), Some(4000)]);
    }

    #[test]
    fn el_403_programa_seis_horas_y_un_fallo_transitorio_no_revoca() {
        let (mut m, _) = arrancada();
        m.manejar(
            Suceso::ResolucionFallida(FalloDeResolucion::Otro("red".into())),
            &mut AzarFijo(0.0),
        );
        assert!(!m.estado().revocado);
        m.manejar(Suceso::ReintentoVencido, &mut AzarFijo(0.0));
        let o = m.manejar(
            Suceso::ResolucionFallida(FalloDeResolucion::Revocada),
            &mut AzarFijo(0.0),
        );
        assert!(o.contains(&Orden::ProgramarReintento(REINTENTO_REVOCADO)));
        let e = m.estado();
        assert!(e.revocado && e.reintento_en == Some(REINTENTO_REVOCADO));
    }

    #[test]
    fn conectar_cancela_el_reintento_y_el_aviso_de_un_nodo_viejo_se_ignora() {
        let (mut m, _) = arrancada();
        let mut a = AzarFijo(0.5);
        m.manejar(
            Suceso::ConexionResuelta {
                url_del_broker: "u".into(),
            },
            &mut a,
        );
        m.manejar(Suceso::NodoCreado(IdNodo(1)), &mut a);
        let datos = DatosDeConexion {
            peer_id: Some("p".into()),
            owner: Some("o".into()),
            cripto_de_peers: Some(true),
            federados: None,
        };
        let o = m.manejar(Suceso::ConexionEstablecida(datos), &mut a);
        assert!(o.contains(&Orden::ProgramarEstabilidad(Duration::from_secs(60))));
        assert!(m.estado().conectado);
        // Aviso de un nodo que no es el actual: ignorado.
        assert!(m.manejar(Suceso::NodoCerrado(IdNodo(9)), &mut a).is_empty());
        assert!(m.estado().conectado);
        let o = m.manejar(Suceso::NodoCerrado(IdNodo(1)), &mut a);
        assert!(o.contains(&Orden::CancelarEstabilidad));
        assert!(!m.estado().conectado);
    }

    #[test]
    fn detener_cancela_y_cierra() {
        let (mut m, _) = arrancada();
        let mut a = AzarFijo(0.5);
        m.manejar(
            Suceso::ConexionResuelta {
                url_del_broker: "u".into(),
            },
            &mut a,
        );
        m.manejar(Suceso::NodoCreado(IdNodo(1)), &mut a);
        let o = m.manejar(Suceso::Detener, &mut a);
        assert_eq!(o, vec![Orden::CerrarNodo(IdNodo(1))]);
        // La conexión que llega tarde se cierra sin adoptarla: segundo cierre del mismo nodo, como
        // en Node (`detener` ya lo cerró y `#connect` lo vuelve a cerrar al terminar).
        let o = m.manejar(
            Suceso::ConexionEstablecida(DatosDeConexion {
                peer_id: None,
                owner: None,
                cripto_de_peers: None,
                federados: None,
            }),
            &mut a,
        );
        assert_eq!(o, vec![Orden::CerrarNodo(IdNodo(1))]);
        assert!(!m.estado().conectado);
    }

    #[test]
    fn un_suceso_fuera_de_fase_se_cuenta() {
        let mut m = Reconexion::nueva(ConfigReconexion::default());
        assert!(m
            .manejar(Suceso::NodoCreado(IdNodo(1)), &mut AzarFijo(0.0))
            .is_empty());
        assert_eq!(m.sucesos_descartados(), 1);
    }
}
