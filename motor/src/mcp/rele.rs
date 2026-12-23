//! Relé del servidor MCP hacia el demonio: conexión, reconexión y traducción de errores.
//!
//! Porte de `src/daemon/fachada.js` (rama IPC) y de la parte de `src/server.js` que habla
//! con ella. El servidor MCP es un cliente fino: la base de datos y el embebedor son del
//! demonio, y aquí solo se piden dos cosas, la lista de herramientas (`admin.tools`, en
//! CADA `tools/list`, para que un demonio recargado propague herramientas nuevas sin
//! empujes) y la ejecución de una (`tool.call`, cuya respuesta se reenvía verbatim).
//!
//! Decisiones del traspaso:
//!
//! - No hay modo directo (D-2/D-3). Sin demonio, o con `ENGRAM_DAEMON=0`, el servidor
//!   sigue vivo y contesta con un error claro; la siguiente petición vuelve a intentar la
//!   conexión (con arranque automático), de modo que un demonio que aparezca después se
//!   aprovecha sin reiniciar el servidor.
//! - Un error al invocar una herramienta viaja como resultado con `isError: true`, no
//!   como error JSON-RPC, para que el modelo lo lea; el de `tools/list` sí es error
//!   JSON-RPC (lo decide quien llama).
//!
//! Reconexión y `notifications/tools/list_changed`. CAUSA RAÍZ (Node): al actualizar
//! Engram el demonio se reinicia con código nuevo, pero el proceso MCP de cada sesión de
//! IDE abierta sigue vivo y reconecta solo en su siguiente llamada; el IDE, sin embargo,
//! conserva el esquema de herramientas que leyó al abrir y descarta en silencio los
//! parámetros nuevos. El servidor declara `listChanged`; faltaba EMITIRLO al reconectar.
//! Se avisa en TODA reconexión tras una caída involuntaria, no solo si cambia la versión
//! (un demonio reiniciado puede traer código nuevo con el mismo número): el coste del
//! aviso es una relectura barata. Un solo aviso por caída, por dos vías:
//!
//! - perezosa: la siguiente llamada reconecta dentro del cliente y, al acabar, se avisa;
//! - proactiva: un hilo vigilante, tras la caída, reintenta a los ~20-40 s (con jitter,
//!   para que las sesiones abiertas no golpeen a la vez al demonio recién reiniciado),
//!   luego a los 60 s y a los 120 s, SIN lanzar el demonio (no debe resucitar uno que
//!   alguien paró a propósito ni ganarle la carrera al servicio que lo relanza).
//!
//! El cerrojo de reconexión del cliente serializa ambas vías, así que no hace falta el
//! contador de llamadas en vuelo que Node usaba para que no se pisaran.
//!
//! Puerta pública: [`Rele`].

use super::mensaje::objeto;
use super::orden::Turno;
use super::salida::Salida;
use crate::cifra::bytes_aleatorios;
use crate::error::ErrorTuberia;
use crate::herramientas::{efecto_de, Efecto};
use crate::hooks::{demonio, Contexto};
use crate::json::{Objeto, Valor};
use crate::panico;
use crate::sincro::bloquear;
use crate::tuberia::TIEMPO_LLAMADA;
use crate::tuberia::{ambito_del_proceso, Aviso, Cliente, ContextoRutas, TipoCliente};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, Weak};
use std::time::Duration;

/// Esperas de los reintentos proactivos tras una caída: aleatoria de 20 a 40 s, 60 s y 120 s.
/// Agotadas, queda solo la vía perezosa.
fn esperas_por_defecto() -> Vec<Duration> {
    // `first_chunk` en vez de indexar: aunque `bytes_aleatorios(2)` entrega dos bytes, la
    // garantía no está en el tipo y un índice fuera de rango sería un pánico en el reintento.
    let jitter_ms = bytes_aleatorios(2)
        .ok()
        .and_then(|b| b.first_chunk::<2>().copied())
        .map(|b| u64::from(u16::from_le_bytes(b)) * 20_000 / 65_535)
        .unwrap_or(10_000);
    vec![
        Duration::from_millis(20_000 + jitter_ms),
        Duration::from_secs(60),
        Duration::from_secs(120),
    ]
}

/// Relé hacia el demonio, compartible entre los hilos que atienden peticiones.
pub struct Rele {
    opciones: crate::tuberia::Opciones,
    /// `false` con `ENGRAM_DAEMON=0` (D-3): no se contacta con el demonio jamás.
    habilitado: bool,
    cliente: Mutex<Option<Arc<Cliente>>>,
    sesion: String,
    /// `client_scope` del proceso: `Nulo` es un valor legítimo («sin proyecto»), distinto
    /// de «el campo no viajó»; por eso se envía SIEMPRE.
    ambito: Valor,
    /// `client_cwd`: carpeta de trabajo de este proceso, que es la que abrió el usuario.
    carpeta: String,
    /// `client_id`: cómo se llama a sí mismo el cliente en `initialize`. Vacío hasta entonces.
    programa: OnceLock<String>,
    salida: Arc<Salida>,
    /// Hay una caída pendiente de aviso.
    caido: AtomicBool,
    esperas: Vec<Duration>,
    /// Cierre voluntario pedido; despierta al vigilante.
    cerrado: (Mutex<bool>, Condvar),
    depuracion: bool,
}

impl Rele {
    /// Crea el relé e intenta conectar YA (como Node antes de abrir el transporte): así el
    /// demonio arranca cuanto antes y se toman los avisos. Si no hay demonio no es un
    /// error: se reintentará en la primera petición que lo necesite.
    pub fn nuevo(ctx: &Contexto, sesion: String, salida: Arc<Salida>) -> Arc<Self> {
        Self::con_esperas(ctx, sesion, salida, esperas_por_defecto())
    }

    /// Como [`Rele::nuevo`] con esperas de reintento propias (pruebas: las reales son de
    /// 20 s a 2 min).
    pub fn con_esperas(
        ctx: &Contexto,
        sesion: String,
        salida: Arc<Salida>,
        esperas: Vec<Duration>,
    ) -> Arc<Self> {
        let mut opciones = demonio::opciones(ctx);
        let rutas = ContextoRutas::del_proceso();
        opciones.tipo = TipoCliente::Mcp;
        let rele = Arc::new(Self {
            opciones,
            habilitado: demonio::permitido(ctx),
            cliente: Mutex::new(None),
            sesion,
            ambito: ambito_del_proceso(&ctx.config, &rutas).map_or(Valor::Nulo, Valor::Texto),
            carpeta: rutas.cwd,
            programa: OnceLock::new(),
            salida,
            caido: AtomicBool::new(false),
            esperas,
            cerrado: (Mutex::new(false), Condvar::new()),
            depuracion: ctx.config.booleano("ENGRAM_DEBUG_CONNECTION", false),
        });
        // Sin demonio no es un error: la primera petición que lo necesite lo reintenta.
        let _ = rele.cliente();
        if rele.depuracion {
            let canal = if rele.conectado() {
                "ipc"
            } else {
                "sin demonio"
            };
            eprintln!(
                "[engram] servidor MCP arrancado (canal: {canal}, sesión {})",
                rele.sesion
            );
        }
        rele
    }

    /// Anota cómo se llama el cliente (`clientInfo.name`). Cuenta la primera vez: es el mismo proceso
    /// toda la sesión.
    pub fn anotar_programa(&self, nombre: &str) {
        let _ = self.programa.set(nombre.to_owned());
    }

    /// Cierto si hay una conexión viva con el demonio.
    pub fn conectado(&self) -> bool {
        bloquear(&self.cliente)
            .as_ref()
            .is_some_and(|c| c.conectado())
    }

    /// Identificador de la sesión MCP (uno por proceso), el que viaja en cada `tool.call`.
    pub fn sesion(&self) -> &str {
        &self.sesion
    }

    /// El cliente del demonio, conectándolo (con arranque automático) si aún no lo está.
    ///
    /// El cerrojo cubre la conexión entera: dos peticiones simultáneas sin demonio no
    /// lanzan dos arranques.
    ///
    /// # Errors
    ///
    /// [`ErrorTuberia::SinDaemon`] (también con `ENGRAM_DAEMON=0`, con su propio texto) y los de
    /// [`Cliente::conectar`].
    fn cliente(self: &Arc<Self>) -> Result<Arc<Cliente>, ErrorTuberia> {
        let mut guardado = bloquear(&self.cliente);
        if let Some(c) = guardado.as_ref() {
            return Ok(Arc::clone(c));
        }
        if !self.habilitado {
            return Err(ErrorTuberia::SinDaemon(
                "ENGRAM_DAEMON=0: el servidor MCP no contacta con el demonio y no tiene modo directo"
                    .to_string(),
            ));
        }
        let cliente = Arc::new(Cliente::conectar(self.opciones.clone())?);
        if let Some(avisos) = cliente.tomar_avisos() {
            let rele = Arc::downgrade(self);
            // Auditoría 09/12, M1-02: la cima del hilo captura (rust.md B.6) y el fallo de `spawn`
            // se dice; sin vigilante nadie avisa de la caída del demonio y antes ni se notaba. En
            // este proceso stdout es el protocolo y el único registro es stderr.
            let lanzado = std::thread::Builder::new()
                .name("mcp-vigilante".to_string())
                .spawn(move || {
                    if let Err(causa) = panico::capturar(|| vigilar(&rele, &avisos)) {
                        eprintln!(
                            "[engram] el vigilante de la conexión cayó por un pánico: {causa}"
                        );
                    }
                });
            if let Err(e) = lanzado {
                eprintln!("[engram] no se pudo crear el vigilante de la conexión: {e}");
            }
        }
        *guardado = Some(Arc::clone(&cliente));
        Ok(cliente)
    }

    /// Lista de herramientas del demonio, ya con la forma del resultado MCP (`{tools: [...]}`).
    ///
    /// Un `tools` ausente o nulo es una lista vacía (`r?.tools ?? []`).
    ///
    /// # Errors
    ///
    /// [`ErrorTuberia`] si falla la conexión con el demonio o este responde con error; quien llama
    /// lo convierte en error JSON-RPC.
    pub fn listar_herramientas(self: &Arc<Self>, turno: &Turno<'_>) -> Result<Valor, ErrorTuberia> {
        let resultado = self.cliente().and_then(|c| {
            c.llamar_notificando(
                "admin.tools",
                Valor::Objeto(Objeto::new()),
                TIEMPO_LLAMADA,
                &|| turno.liberar(),
            )
        });
        self.avisar_si_reconectado();
        let tools = match resultado?.campo("tools") {
            None | Some(Valor::Nulo) => Valor::Lista(Vec::new()),
            Some(t) => t.clone(),
        };
        Ok(objeto([("tools", tools)]))
    }

    /// Invoca una herramienta y devuelve la respuesta MCP del demonio TAL CUAL.
    ///
    /// Cualquier fallo (sin demonio, herramienta no registrada, tiempo agotado, caída a
    /// mitad de la llamada...) se devuelve como resultado `isError` legible, no como error
    /// JSON-RPC ni reventando el proceso: la llamada siguiente se auto-cura sola
    /// (el cliente reconecta). Lo primero que pide la sesión puede tardar (calentamiento del
    /// modelo en el demonio): [`Cliente::llamar_por_defecto`] da 60 s a la primera como mínimo,
    /// 120 s a las herramientas que escriben y 30 s al resto.
    pub fn llamar_herramienta(
        self: &Arc<Self>,
        nombre: &str,
        argumentos: Option<Valor>,
        turno: &Turno<'_>,
    ) -> Valor {
        let efecto = efecto_de(nombre, argumentos.as_ref());
        let params = objeto([
            ("name", Valor::Texto(nombre.to_string())),
            (
                "args",
                argumentos.unwrap_or_else(|| Valor::Objeto(Objeto::new())),
            ),
            ("session_id", Valor::Texto(self.sesion.clone())),
            ("client_scope", self.ambito.clone()),
            ("client_cwd", Valor::Texto(self.carpeta.clone())),
            (
                "client_id",
                self.programa
                    .get()
                    .map_or(Valor::Nulo, |p| Valor::Texto(p.clone())),
            ),
        ]);
        let resultado = self.cliente().and_then(|c| {
            c.llamar_por_defecto_notificando("tool.call", params, &|| turno.liberar())
        });
        self.avisar_si_reconectado();
        resultado.unwrap_or_else(|e| respuesta_error(&e, efecto))
    }

    /// Cierra la conexión y despierta al vigilante. Idempotente.
    pub fn cerrar(&self) {
        {
            let (flag, cv) = &self.cerrado;
            *bloquear(flag) = true;
            cv.notify_all();
        }
        // Soltar el `Arc` además de cerrar: sin la última referencia el cliente no se
        // destruye y el hilo vigilante (que espera avisos) no termina nunca.
        let cliente = bloquear(&self.cliente).take();
        if let Some(c) = cliente {
            c.cerrar();
        }
    }

    /// Emite UN aviso de lista cambiada si hubo una caída y ya hay conexión viva.
    ///
    /// El `swap` consume el testigo de forma atómica: la vía perezosa y la proactiva
    /// pueden llegar a la vez y solo una avisa.
    fn avisar_si_reconectado(&self) {
        if !self.caido.load(Ordering::SeqCst) || !self.conectado() {
            return;
        }
        if self.caido.swap(false, Ordering::SeqCst) {
            self.salida.lista_cambiada();
        }
    }

    fn cerrado(&self) -> bool {
        *bloquear(&self.cerrado.0)
    }

    /// Duerme `espera` o hasta el cierre. Devuelve `false` si se cerró (hay que parar).
    fn dormir(&self, espera: Duration) -> bool {
        let (flag, cv) = &self.cerrado;
        let (cerrado, _) = cv
            .wait_timeout_while(bloquear(flag), espera, |c| !*c)
            .unwrap_or_else(PoisonError::into_inner);
        !*cerrado
    }

    /// Reacción a una caída involuntaria de la conexión: reintentos proactivos escalonados.
    fn tras_caida(&self) {
        self.caido.store(true, Ordering::SeqCst);
        for espera in &self.esperas {
            if !self.dormir(*espera) {
                return;
            }
            // La vía perezosa ya reconectó y avisó: no queda nada que hacer.
            if !self.caido.load(Ordering::SeqCst) {
                return;
            }
            let cliente = bloquear(&self.cliente).clone();
            let Some(cliente) = cliente else { return };
            if cliente.reconectar_sin_arrancar().is_ok() {
                self.avisar_si_reconectado();
                return;
            }
        }
    }
}

/// Cuerpo del hilo vigilante: espera avisos del demonio hasta que el cliente se suelta.
///
/// Los empujes (`oido.toque`...) no los usa el servidor MCP. Solo cuenta [`Aviso::Caida`].
/// Tiene `Weak` y no `Arc` del relé para no retenerlo: cuando se cierra, el cliente se
/// destruye, el canal se desconecta y el hilo termina solo.
fn vigilar(rele: &Weak<Rele>, avisos: &Receiver<Aviso>) {
    while let Ok(aviso) = avisos.recv() {
        let Some(r) = rele.upgrade() else { return };
        if aviso == Aviso::Caida && !r.cerrado() {
            r.tras_caida();
        }
    }
}

/// Texto de un fallo del canal. El comienzo (`[engram] no se pudo contactar con el daemon
/// (<código>): <mensaje>.`) es el de Node y lo fija la paridad; lo que va detrás depende de la
/// causa. CAUSA RAÍZ del arreglo: un tiempo agotado no significa que el demonio esté reiniciándose,
/// sino que no contestó a tiempo y la operación pudo completarse (él no se entera de que el cliente
/// dejó de esperar). Por eso el consejo tras un `timeout` sale del [`Efecto`] de la herramienta, y
/// «puede estar reiniciándose» queda solo para cuando no hay conexión con el demonio. Igual la
/// conexión caída con la llamada en vuelo (entrega ambigua: también pudo completarse), y los
/// rechazos de identidad o de versión no son reinicios: reintentar tal cual no los arregla.
#[warn(clippy::wildcard_enum_match_arm)]
fn texto_de_error(e: &ErrorTuberia, efecto: Efecto) -> String {
    let consejo = match e {
        ErrorTuberia::Timeout(_) => efecto.al_agotarse(),
        ErrorTuberia::ConexionCaida(_) => efecto.al_caer_la_conexion(),
        ErrorTuberia::Unauthorized(_) => {
            "El daemon no aceptó la identidad de este cliente (token no válido o ya cambiado); \
             reintentar no lo arregla. Reinicia el cliente para que lea el token vigente."
                .to_string()
        }
        ErrorTuberia::ProtoIncompatible(_) => {
            "El daemon habla una versión del protocolo más nueva que la de este cliente; \
             reintentar no lo arregla. Actualiza Engram en este cliente."
                .to_string()
        }
        ErrorTuberia::BaseOcupada(_) => {
            "Si acabas de reiniciar o actualizar Engram, espera unos segundos y reintenta. Si no, \
             reintentar no lo arregla: usa la base desde un solo Engram o da a este la suya con \
             MCP_MEMORY_DB en su `.env`."
                .to_string()
        }
        // Enumeradas a propósito, sin comodín: una variante nueva no compila hasta que se decide
        // qué consejo le toca, en vez de heredar en silencio el de «reiniciándose».
        ErrorTuberia::BadRequest(_)
        | ErrorTuberia::Forbidden(_)
        | ErrorTuberia::UnknownTool(_)
        | ErrorTuberia::UnknownHook(_)
        | ErrorTuberia::ToolError(_)
        | ErrorTuberia::Overloaded(_)
        | ErrorTuberia::NotImplemented(_)
        | ErrorTuberia::ShuttingDown(_)
        | ErrorTuberia::Internal(_)
        | ErrorTuberia::SinDaemon(_)
        | ErrorTuberia::SinConexion(_)
        | ErrorTuberia::Desconocido { .. } => {
            "Reintenta la operación; el daemon puede estar reiniciándose.".to_string()
        }
    };
    format!(
        "[engram] no se pudo contactar con el daemon ({}): {}. {consejo}",
        e.codigo(),
        e.mensaje()
    )
}

/// Resultado MCP de un fallo del canal, con el texto de [`texto_de_error`].
fn respuesta_error(e: &ErrorTuberia, efecto: Efecto) -> Valor {
    let texto = texto_de_error(e, efecto);
    objeto([
        (
            "content",
            Valor::Lista(vec![objeto([
                ("type", Valor::Texto("text".to_string())),
                ("text", Valor::Texto(texto)),
            ])]),
        ),
        ("isError", Valor::Booleano(true)),
    ])
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::demonio::cerrojo_base::MOTIVO_BASE_OCUPADA;
    use crate::herramientas::efecto_de;

    fn agotado(nombre: &str) -> String {
        let e = ErrorTuberia::Timeout("timeout de 120000 ms en tool.call".to_string());
        texto_de_error(&e, efecto_de(nombre, None))
    }

    /// El comienzo lo fija la paridad con Node; el resto dice la verdad de un timeout.
    #[test]
    fn el_timeout_de_remember_dice_que_pudo_guardarse_y_que_reintentar_es_seguro() {
        let t = agotado("remember");
        assert!(
            t.starts_with("[engram] no se pudo contactar con el daemon (timeout): "),
            "{t}"
        );
        assert!(t.contains("puede haberse completado"), "{t}");
        assert!(t.contains("Reintentarla es seguro"), "{t}");
        assert!(!t.contains("reiniciándose"), "{t}");
    }

    #[test]
    fn el_timeout_de_forget_pide_comprobar_antes_de_repetir() {
        let t = agotado("forget");
        assert!(t.contains("puede haberse completado"), "{t}");
        assert!(t.contains("Comprueba su estado antes de repetirla"), "{t}");
        assert!(!t.contains("reiniciándose"), "{t}");
    }

    #[test]
    fn el_timeout_de_una_lectura_permite_repetir_sin_mas() {
        let t = agotado("recall");
        assert!(t.contains("puedes repetir la consulta sin más"), "{t}");
        assert!(!t.contains("reiniciándose"), "{t}");
    }

    fn caida(nombre: &str) -> String {
        let e =
            ErrorTuberia::ConexionCaida("conexión cerrada con la petición en vuelo".to_string());
        texto_de_error(&e, efecto_de(nombre, None))
    }

    /// La conexión murió con la llamada en vuelo: entrega ambigua, mismo riesgo que un timeout
    /// (la operación pudo completarse), así que mismo dueño del consejo y nada de «reiniciándose».
    #[test]
    fn la_conexion_caida_en_una_escritura_dice_que_pudo_completarse() {
        let t = caida("remember");
        assert!(
            t.starts_with("[engram] no se pudo contactar con el daemon (conexion_caida): "),
            "{t}"
        );
        assert!(t.contains("puede haberse completado"), "{t}");
        assert!(t.contains("Reintentarla es seguro"), "{t}");
        assert!(!t.contains("reiniciándose"), "{t}");
        let t = caida("forget");
        assert!(t.contains("Comprueba su estado antes de repetirla"), "{t}");
        let t = caida("recall");
        assert!(t.contains("puedes repetir la consulta sin más"), "{t}");
    }

    /// Un rechazo de identidad o de versión no es un reinicio: reintentar tal cual no lo arregla.
    #[test]
    fn unauthorized_y_proto_incompatible_dicen_lo_que_pasa() {
        let u = texto_de_error(
            &ErrorTuberia::Unauthorized("prueba inválida".to_string()),
            efecto_de("recall", None),
        );
        assert!(u.starts_with("[engram] no se pudo contactar con el daemon (unauthorized): "));
        assert!(u.contains("no aceptó la identidad"), "{u}");
        assert!(!u.contains("reiniciándose"), "{u}");
        let p = texto_de_error(
            &ErrorTuberia::ProtoIncompatible("proto 9".to_string()),
            efecto_de("recall", None),
        );
        assert!(p.contains("versión del protocolo"), "{p}");
        assert!(!p.contains("reiniciándose"), "{p}");
    }

    /// Con la base en manos de otro Engram, «puede estar reiniciándose» haría reintentar para nada.
    #[test]
    fn la_base_ocupada_dice_quien_la_tiene_y_como_salir() {
        let e = ErrorTuberia::BaseOcupada(MOTIVO_BASE_OCUPADA.to_string());
        let t = texto_de_error(&e, efecto_de("remember", None));
        assert!(
            t.contains("(base_ocupada): esta base ya la sirve otro"),
            "{t}"
        );
        assert!(t.contains("MCP_MEMORY_DB"), "{t}");
        assert!(!t.contains("reiniciándose"), "{t}");
    }

    /// «Reiniciándose» sigue saliendo cuando de verdad no hay conexión con el demonio.
    #[test]
    fn sin_conexion_sigue_hablando_de_reinicio() {
        let e = ErrorTuberia::SinConexion("no hay conexión viva con el daemon".to_string());
        let t = texto_de_error(&e, efecto_de("remember", None));
        assert!(t.starts_with("[engram] no se pudo contactar con el daemon (sin_conexion): "));
        assert!(t.ends_with("el daemon puede estar reiniciándose."), "{t}");
    }
}
