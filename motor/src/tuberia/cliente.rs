//! Cliente de la tubería del demonio: descubrimiento, arranque automático,
//! reconexión y política de reintentos (contrato `docs/daemon-ipc.md` §5 y §6).
//!
//! Es la pieza ÚNICA que usarán los hooks, el servidor MCP y la consola: porte de
//! `DaemonCliente` de `src/daemon/cliente.js`. Un [`Cliente`] se puede compartir
//! entre hilos (`Arc<Cliente>`) y llamar a la vez: el servidor MCP atiende
//! peticiones concurrentes.
//!
//! Política de reintentos (§5), con su porqué: solo se reintenta, UNA vez y contra un
//! demonio nuevo, lo que consta que el demonio NO ejecutó (`sin_conexion`,
//! `sin_daemon`, `shutting_down`). `conexion_caida` y `timeout` no: la llamada
//! estaba en vuelo y pudo ser una mutación no idempotente (`remember`,
//! `mark_useful`) ejecutada justo antes de morir; se propagan y decide el llamador,
//! y la llamada SIGUIENTE se cura sola reconectando.
//!
//! Un solo intento de reconexión a la vez: varios hilos que descubren a la vez que la
//! conexión cayó esperan a UNO (cerrojo de reconexión) y los demás reutilizan la
//! sesión nueva. CAUSA RAÍZ (colgado tras reiniciar el demonio, en Node): cada
//! petición paralela abría su propia conexión, compartían el estado del saludo, los
//! saludos vencían, cada uno lanzaba su arranque y el siguiente intento destruía la
//! conexión ya sana con llamadas en vuelo.
//!
//! Puerta pública: [`Cliente`], [`Opciones`], [`LlaveDemonio`], [`TIEMPO_LLAMADA`],
//! [`TIEMPO_PRIMERA_LLAMADA`], [`TIEMPO_ESCRITURA`].

use super::arranque::{esperar_con_retroceso, lanzar_demonio, PlanArranque, PRESUPUESTO_ARRANQUE};
use super::compat_node::ContextoRutas;
use super::extremo::{resolver_instancia, Instancia};
use super::sesion::{Aviso, Sesion, TipoCliente, CAPACIDAD_DE_AVISOS};
use super::transporte::Conexion;
use super::usuario::nombre_usuario;
use crate::actualizador::diario::Apertura;
use crate::cifra::comparar_tiempo_constante;
use crate::compat_js::recortar_js;
use crate::config::Config;
use crate::error::ErrorTuberia;
use crate::herramientas::efecto_de;
use crate::json::Valor;
use crate::rutas::Rutas;
use crate::sincro::bloquear;
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Tiempo máximo de conexión y saludo (contrato §6.1: 1 s).
pub const TIEMPO_CONEXION: Duration = Duration::from_millis(1000);
/// Tiempo máximo por llamada por defecto (contrato §6.4: 30 s).
pub const TIEMPO_LLAMADA: Duration = Duration::from_secs(30);
/// Tiempo máximo de `hook.event` y de la primera `tool.call` de la sesión (contrato
/// §6.4: 60 s): pueden tener que esperar al calentamiento perezoso del modelo.
pub const TIEMPO_PRIMERA_LLAMADA: Duration = Duration::from_secs(60);
/// Tiempo máximo de una `tool.call` que escribe en el almacén (120 s). Guardar exige calcular un
/// vector y con la máquina muy cargada pasa de 30 s; el demonio atiende en serie y NO se entera de
/// que el cliente dejó de esperar, así que termina y guarda igualmente: un tope corto convertía un
/// guardado correcto en un «timeout» engañoso. Qué herramientas escriben lo decide
/// [`crate::herramientas::efecto_de`], no este módulo.
pub const TIEMPO_ESCRITURA: Duration = Duration::from_secs(120);

/// Cómo conectarse al demonio.
#[derive(Debug, Clone)]
pub struct Opciones {
    /// Ruta de la base de datos (de ella sale el extremo). Quien llama la resuelve
    /// con [`Rutas::ruta_bd`] (valor de `MCP_MEMORY_DB`) o la fija a mano en pruebas.
    pub ruta_bd: PathBuf,
    /// Quién se conecta.
    pub tipo: TipoCliente,
    /// Si puede lanzar el demonio cuando nadie escucha. Un `engram status` que solo
    /// quiere saber si hay demonio lo apaga.
    pub arrancar_demonio: bool,
    /// Raíz de la instalación (de ella sale el demonio que se lanza, `rutas::demonio`). `None`
    /// la detecta desde el ejecutable en marcha.
    pub raiz: Option<PathBuf>,
    /// Presupuesto total del arranque automático (contrato §6.2: 3 s).
    pub presupuesto_arranque: Duration,
    /// Variables extra para el demonio que se lance (las pruebas apagan colmena,
    /// REST y precarga). No son variables del catálogo: son del arnés, no de Engram.
    pub entorno_demonio: Vec<(String, String)>,
    /// Programa y argumentos con que lanzar el demonio en lugar de los de la raíz; `None` (lo
    /// normal) = los que decide `rutas::demonio`. Solo para pruebas: `tuberia_e2e` relanza su
    /// propio binario filtrado a la prueba que sirve de demonio (el ejecutable `engram` no existe
    /// en las pruebas del motor).
    pub demonio_forzado: Option<(OsString, Vec<OsString>)>,
    /// Entorno del que salen `XDG_RUNTIME_DIR` y el directorio temporal (solo Unix).
    pub config: Config,
    /// Quien conecta ES el actualizador y ya tiene el cerrojo de la instalación: su arranque del
    /// demonio se salta la consulta de «actualización en curso» (ver
    /// `arranque::permiso_de_arranque`). Todo lo demás (hooks, oído, puente, consola) lo deja a
    /// `false`: es la vía explícita, no un valor por defecto cómodo.
    pub bajo_cerrojo_del_actualizador: bool,
}

impl Opciones {
    /// Opciones por defecto: puede arrancar el demonio (el de la raíz) y presupuesto del contrato.
    pub fn nuevas(ruta_bd: impl Into<PathBuf>, tipo: TipoCliente) -> Self {
        Self {
            ruta_bd: ruta_bd.into(),
            tipo,
            arrancar_demonio: true,
            raiz: None,
            presupuesto_arranque: PRESUPUESTO_ARRANQUE,
            entorno_demonio: Vec::new(),
            demonio_forzado: None,
            config: Config::desde_proceso(),
            bajo_cerrojo_del_actualizador: false,
        }
    }
}

/// Cliente de la tubería, compartible entre hilos.
pub struct Cliente {
    opciones: Opciones,
    instancia: Instancia,
    sesion: Mutex<Option<Arc<Sesion>>>,
    /// Serializa conectar/reconectar: ver la cabecera del módulo.
    reconexion: Mutex<()>,
    avisos_tx: SyncSender<Aviso>,
    avisos_rx: Mutex<Option<Receiver<Aviso>>>,
    cerrado: AtomicBool,
    /// Cierto hasta que sale la primera `tool.call` (usa el tiempo largo).
    primera_tool: AtomicBool,
}

/// La llave del demonio tal cual la lee un cliente de `daemon.token`: firma el saludo de la
/// tubería y abre el REST local del panel (`Authorization: Bearer`). Es la MISMA en los dos sitios
/// a propósito: quien puede leer el fichero ya puede leer la base, así que no amplía el perímetro.
///
/// Envoltorio y no `String` para que no se cuele en un registro ni en un mensaje: `Debug` no la
/// enseña y la igualdad es en tiempo constante. Quien de verdad la necesita en claro (el saludo,
/// la URL del panel) la pide con [`LlaveDemonio::texto`].
#[derive(Clone)]
pub struct LlaveDemonio(String);

impl LlaveDemonio {
    /// El valor en claro. Nunca debe ir a un registro ni a un mensaje de error.
    pub fn texto(&self) -> &str {
        &self.0
    }

    /// Una llave fabricada, para las pruebas de quien la recibe (la de verdad solo sale del
    /// fichero).
    #[cfg(test)]
    pub(crate) fn de_prueba(texto: &str) -> LlaveDemonio {
        LlaveDemonio(texto.to_string())
    }
}

impl fmt::Debug for LlaveDemonio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LlaveDemonio(oculta)")
    }
}

impl PartialEq for LlaveDemonio {
    fn eq(&self, otra: &Self) -> bool {
        comparar_tiempo_constante(self.0.as_bytes(), otra.0.as_bytes())
    }
}

impl Eq for LlaveDemonio {}

/// Lee `daemon.token`: el ÚNICO sitio del lado cliente que sabe cómo se lee (UTF-8 con
/// sustitución, recorte de espacios de JavaScript). `None` si no existe o está vacío: la ausencia
/// se trata como «sin demonio» (reintentable), lo que cubre también la ventana microscópica entre
/// que el demonio abre su extremo y escribe el token; se relee en cada intento.
fn leer_token(ruta: &std::path::Path) -> Option<LlaveDemonio> {
    let texto = crate::lectura_acotada::leer_texto_laxo(ruta, super::saludo::TOPE_TESTIGO).ok()?;
    let t = recortar_js(&texto);
    (!t.is_empty()).then(|| LlaveDemonio(t.to_string()))
}

impl Cliente {
    /// Conecta con el demonio, arrancándolo si hace falta y `opciones.arrancar_demonio` lo permite.
    ///
    /// # Errors
    ///
    /// [`ErrorTuberia::SinDaemon`] si no hay demonio y no se pudo arrancar dentro del presupuesto
    /// (el llamador decide el modo degradado); `unauthorized` si el token no es el del demonio;
    /// `proto_incompatible`; o `internal` si no se puede calcular el extremo.
    pub fn conectar(opciones: Opciones) -> Result<Self, ErrorTuberia> {
        let ctx = ContextoRutas::del_proceso();
        let usuario = nombre_usuario()?;
        let instancia = resolver_instancia(
            &ctx,
            &usuario,
            &opciones.ruta_bd.to_string_lossy(),
            &opciones.config,
        )?;
        let (avisos_tx, avisos_rx) = sync_channel(CAPACIDAD_DE_AVISOS);
        let cliente = Self {
            opciones,
            instancia,
            sesion: Mutex::new(None),
            reconexion: Mutex::new(()),
            avisos_tx,
            avisos_rx: Mutex::new(Some(avisos_rx)),
            cerrado: AtomicBool::new(false),
            primera_tool: AtomicBool::new(true),
        };
        cliente.restablecer(None)?;
        Ok(cliente)
    }

    /// La llave del demonio de esta instancia, leída ahora de su `daemon.token` (la misma que
    /// firmó el saludo, salvo que el demonio se haya reiniciado entretanto). `None` si el fichero
    /// no existe o está vacío. La usa `engram panel` para componer la URL del panel.
    pub fn llave(&self) -> Option<LlaveDemonio> {
        leer_token(&self.instancia.ruta_token)
    }

    /// Cierto si hay una conexión viva.
    pub fn conectado(&self) -> bool {
        self.sesion_actual().is_some_and(|s| s.viva())
    }

    /// Versión del demonio al que se está conectado.
    pub fn version(&self) -> Option<String> {
        self.sesion_actual()?.version().map(str::to_string)
    }

    /// `proto` del demonio al que se está conectado.
    pub fn proto(&self) -> Option<u64> {
        self.sesion_actual()?.proto()
    }

    /// Recibe los avisos del demonio (empujes sin `id`) y las caídas. Solo se puede
    /// tomar UNA vez: el canal sobrevive a las reconexiones, así que quien lo toma ve
    /// un flujo continuo (con un [`Aviso::Caida`] por cada caída no voluntaria). La cola es
    /// acotada ([`CAPACIDAD_DE_AVISOS`]): quien la toma debe vaciarla según llegan.
    pub fn tomar_avisos(&self) -> Option<Receiver<Aviso>> {
        bloquear(&self.avisos_rx).take()
    }

    /// `metodo(params) -> result` con tiempo máximo `tiempo` y la política de §5:
    /// ante un error reintentable hace UNA reconexión transparente y repite la
    /// llamada con los mismos `params` (el `session_id` viaja dentro, no es estado
    /// del transporte).
    ///
    /// Se puede llamar desde varios hilos a la vez.
    ///
    /// # Errors
    ///
    /// Los del contrato (§5) y los locales; si el reintento no logra demonio se propaga el error
    /// ORIGINAL.
    pub fn llamar(
        &self,
        metodo: &str,
        params: Valor,
        tiempo: Duration,
    ) -> Result<Valor, ErrorTuberia> {
        self.llamar_notificando(metodo, params, tiempo, &|| {})
    }

    /// Como [`Cliente::llamar`] avisando con `enviada` cuando la petición ha salido entera por
    /// la conexión (ver [`Sesion::llamar_notificando`]). Solo cubre el PRIMER intento: si hay
    /// que reconectar y repetir, el orden de envío ya no es el de llegada y no se promete.
    ///
    /// # Errors
    ///
    /// Los de [`Cliente::llamar`].
    pub fn llamar_notificando(
        &self,
        metodo: &str,
        params: Valor,
        tiempo: Duration,
        enviada: &dyn Fn(),
    ) -> Result<Valor, ErrorTuberia> {
        let usada = self.sesion_actual();
        let primero = match &usada {
            Some(s) => s.llamar_notificando(metodo, &params, tiempo, enviada),
            None => Err(ErrorTuberia::SinConexion(
                "no hay conexión viva con el daemon".to_string(),
            )),
        };
        let error = match primero {
            Err(e) if e.reintentable() => e,
            otro => return otro,
        };
        match self.restablecer(usada.as_ref()) {
            Ok(nueva) => nueva.llamar(metodo, &params, tiempo),
            Err(_) => Err(error),
        }
    }

    /// Como [`Cliente::llamar`] con el tiempo del contrato (§6.4): 60 s para
    /// `hook.event` y para la primera `tool.call` de la vida del cliente (puede
    /// calentar el embebedor), 30 s para el resto.
    ///
    /// # Errors
    ///
    /// Los de [`Cliente::llamar`].
    pub fn llamar_por_defecto(&self, metodo: &str, params: Valor) -> Result<Valor, ErrorTuberia> {
        self.llamar_por_defecto_notificando(metodo, params, &|| {})
    }

    /// Como [`Cliente::llamar_por_defecto`] con el aviso de envío de [`Cliente::llamar_notificando`].
    ///
    /// # Errors
    ///
    /// Los de [`Cliente::llamar`].
    pub fn llamar_por_defecto_notificando(
        &self,
        metodo: &str,
        params: Valor,
        enviada: &dyn Fn(),
    ) -> Result<Valor, ErrorTuberia> {
        let tiempo = tiempo_del_contrato(metodo, &params, &self.primera_tool);
        self.llamar_notificando(metodo, params, tiempo, enviada)
    }

    /// Reconecta SIN lanzar el demonio si no hay uno escuchando (un solo intento).
    ///
    /// Es el reintento proactivo del servidor MCP tras una caída (porte de `cli.conectar()`
    /// de la fachada de Node, que tampoco hacía `ensureDaemon`): no debe resucitar un demonio
    /// que alguien paró a propósito ni ganarle la carrera al servicio del sistema que lo
    /// relanza tras actualizar. Si ya hay una sesión viva (otro hilo reconectó antes) no
    /// hace nada.
    ///
    /// # Errors
    ///
    /// Los de la conexión; tras [`Cliente::cerrar`], `sin_conexion`.
    pub fn reconectar_sin_arrancar(&self) -> Result<(), ErrorTuberia> {
        self.restablecer_con(None, false).map(|_| ())
    }

    /// Cierra la conexión (idempotente). Un intento de conexión en curso en otro
    /// hilo se rinde en cuanto puede y quienes esperaban reciben `sin_conexion`; tras
    /// cerrar, el cliente ya no reconecta.
    pub fn cerrar(&self) {
        self.cerrado.store(true, Ordering::SeqCst);
        let sesion = bloquear(&self.sesion).take();
        if let Some(s) = sesion {
            s.cerrar();
        }
    }

    fn sesion_actual(&self) -> Option<Arc<Sesion>> {
        bloquear(&self.sesion).clone()
    }

    /// Deja una sesión viva en `self.sesion` y la devuelve. `vista` es la sesión con
    /// la que acaba de fallar quien llama: si entre tanto OTRO hilo ya instaló una
    /// distinta y viva, se reutiliza en vez de reconectar de nuevo.
    fn restablecer(&self, vista: Option<&Arc<Sesion>>) -> Result<Arc<Sesion>, ErrorTuberia> {
        self.restablecer_con(vista, self.opciones.arrancar_demonio)
    }

    /// Como [`Cliente::restablecer`] pero eligiendo si se puede lanzar el demonio. Existe
    /// para [`Cliente::reconectar_sin_arrancar`]; el resto del cliente sigue la opción.
    fn restablecer_con(
        &self,
        vista: Option<&Arc<Sesion>>,
        arrancar: bool,
    ) -> Result<Arc<Sesion>, ErrorTuberia> {
        let _g = bloquear(&self.reconexion);
        if self.cerrado.load(Ordering::SeqCst) {
            return Err(ErrorTuberia::SinConexion(
                "cierre voluntario con la conexión en curso".to_string(),
            ));
        }
        if let Some(actual) = self.sesion_actual() {
            let es_la_que_fallo = vista.is_some_and(|v| Arc::ptr_eq(v, &actual));
            if actual.viva() && !es_la_que_fallo {
                return Ok(actual);
            }
            // Muerta, o viva pero a punto de morir (`shutting_down`): se descarta y se
            // rechaza lo que llevara en vuelo antes de abrir la nueva.
            bloquear(&self.sesion).take();
            actual.cerrar();
        }
        let nueva = if arrancar {
            self.conectar_arrancando()?
        } else {
            self.conectar_una_vez()?
        };
        if self.cerrado.load(Ordering::SeqCst) {
            // `cerrar()` llegó mientras se conectaba: un cierre voluntario no deja
            // una conexión viva que retenga el proceso.
            nueva.cerrar();
            return Err(ErrorTuberia::SinConexion(
                "cierre voluntario con la conexión en curso".to_string(),
            ));
        }
        *bloquear(&self.sesion) = Some(Arc::clone(&nueva));
        Ok(nueva)
    }

    /// Un intento de conexión + saludo dentro de [`TIEMPO_CONEXION`], sin arrancar nada.
    fn conectar_una_vez(&self) -> Result<Arc<Sesion>, ErrorTuberia> {
        let token = leer_token(&self.instancia.ruta_token).ok_or_else(|| {
            ErrorTuberia::SinDaemon("no existe daemon.token: no hay daemon vivo".to_string())
        })?;
        let limite = Instant::now() + TIEMPO_CONEXION;
        let conexion = Conexion::abrir(&self.instancia.extremo, limite)?;
        let restante = limite.saturating_duration_since(Instant::now());
        Sesion::establecer(
            conexion,
            token.texto(),
            self.opciones.tipo,
            restante,
            self.avisos_tx.clone(),
        )
    }

    /// Descubrimiento + arranque (§6.1-6.2): conectar; si no hay demonio, lanzarlo
    /// desligado y reintentar con retroceso hasta agotar el presupuesto.
    ///
    /// `unauthorized` y `proto_incompatible` NO disparan el arranque: lanzar otro
    /// demonio no los arregla (chocaría con el que ya ocupa el extremo y saldría) y
    /// solo se gastarían 3 s. Node los trataba como «sin demonio» y perdía el motivo.
    fn conectar_arrancando(&self) -> Result<Arc<Sesion>, ErrorTuberia> {
        match self.conectar_una_vez() {
            Ok(s) => return Ok(s),
            Err(e @ (ErrorTuberia::Unauthorized(_) | ErrorTuberia::ProtoIncompatible(_))) => {
                return Err(e)
            }
            Err(_) => {}
        }
        let plan = self.plan_arranque()?;
        lanzar_demonio(&plan)?;
        let mut ultimo = None;
        let conseguida = esperar_con_retroceso(self.opciones.presupuesto_arranque, || {
            if self.cerrado.load(Ordering::SeqCst) {
                return None;
            }
            match self.conectar_una_vez() {
                Ok(s) => Some(s),
                Err(e) => {
                    ultimo = Some(e);
                    None
                }
            }
        });
        match (conseguida, ultimo) {
            (Some(s), _) => Ok(s),
            (
                None,
                Some(e @ (ErrorTuberia::Unauthorized(_) | ErrorTuberia::ProtoIncompatible(_))),
            ) => Err(e),
            (None, _) => Err(ErrorTuberia::SinDaemon(motivo_sin_demonio(
                &plan.directorio,
                self.opciones.presupuesto_arranque,
            ))),
        }
    }

    fn plan_arranque(&self) -> Result<PlanArranque, ErrorTuberia> {
        let raiz = match &self.opciones.raiz {
            Some(r) => r.clone(),
            None => Rutas::detectar()
                .map_err(|e| {
                    ErrorTuberia::SinDaemon(format!("no se sabe dónde está el demonio: {e}"))
                })?
                .raiz()
                .to_path_buf(),
        };
        Ok(plan_para(&self.opciones, raiz))
    }
}

/// Tiempo máximo de `metodo` según el contrato: 60 s para `hook.event`, y para `tool.call` el de
/// [`tiempo_de_tool_call`]; 30 s el resto. `primera_tool` es el testigo «aún no ha salido ninguna
/// `tool.call`»: se consume aquí, en cada `tool.call`, para que solo la primera lo use.
fn tiempo_del_contrato(metodo: &str, params: &Valor, primera_tool: &AtomicBool) -> Duration {
    match metodo {
        "hook.event" => TIEMPO_PRIMERA_LLAMADA,
        "tool.call" => tiempo_de_tool_call(params, primera_tool.swap(false, Ordering::SeqCst)),
        _ => TIEMPO_LLAMADA,
    }
}

/// Tope de una `tool.call`: 120 s si la herramienta escribe y 30 s si lee. La primera de la sesión
/// puede además esperar al calentamiento del modelo, así que nunca baja de 60 s: el margen que ya
/// tenía no se recorta por mirar la herramienta.
fn tiempo_de_tool_call(params: &Valor, primera: bool) -> Duration {
    let nombre = params
        .campo("name")
        .and_then(Valor::como_texto)
        .unwrap_or("");
    let base = if efecto_de(nombre, params.campo("args")).escribe() {
        TIEMPO_ESCRITURA
    } else {
        TIEMPO_LLAMADA
    };
    if primera {
        base.max(TIEMPO_PRIMERA_LLAMADA)
    } else {
        base
    }
}

/// Por qué no respondió el demonio recién lanzado en la instalación `raiz`. Causa raíz que
/// corrige: cuando la guarda del diario del actualizador le impide abrir, el demonio muere con su
/// motivo en su propio registro y el cliente, que lo lanzó sin salida estándar, solo veía «no
/// respondió»: el usuario reintentaba sin saber que hay una actualización interrumpida. El texto y
/// la orden son de [`Apertura`] (una lectura del diario, solo en este camino de fallo); aquí no se
/// repiten.
fn motivo_sin_demonio(raiz: &std::path::Path, presupuesto: Duration) -> String {
    match Apertura::en(&Rutas::desde_raiz(raiz).datos()).aviso() {
        Some(aviso) => format!("el daemon no arranca: {aviso}"),
        None => format!(
            "el daemon no respondió en {} ms tras lanzarlo",
            presupuesto.as_millis()
        ),
    }
}

/// Plan de arranque de `raiz`: la orden la fija el dueño de la regla (`Rutas::demonio`), nunca
/// este módulo, para que cliente y servicio lancen siempre el mismo demonio. Solo
/// `demonio_forzado` (pruebas) la sustituye.
fn plan_para(opciones: &Opciones, raiz: PathBuf) -> PlanArranque {
    let (programa, argumentos) = match &opciones.demonio_forzado {
        Some(forzado) => forzado.clone(),
        None => Rutas::desde_raiz(&raiz).demonio().orden(),
    };
    PlanArranque {
        programa,
        argumentos,
        directorio: raiz,
        ruta_bd: opciones.ruta_bd.clone(),
        entorno: opciones.entorno_demonio.clone(),
        bajo_cerrojo_del_actualizador: opciones.bajo_cerrojo_del_actualizador,
    }
}

impl Drop for Cliente {
    fn drop(&mut self) {
        // Sin esto, soltar el cliente dejaría el hilo lector vivo sobre una conexión
        // que nadie usa (retendría el proceso y el extremo del demonio).
        self.cerrar();
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::servicio::entorno::orden_del_producto;

    fn raiz_temporal(nombre: &str, repositorio: bool) -> PathBuf {
        let d = std::env::temp_dir().join(format!("engram-plan-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        crate::rutas::instalacion::marcar(&d).unwrap();
        if repositorio {
            std::fs::write(d.join("package.json"), "{\"name\":\"sugo-labs-engram\"}").unwrap();
        }
        d
    }

    fn tool(nombre: &str, args: Valor) -> Valor {
        crate::json::objeto([("name", Valor::Texto(nombre.to_string())), ("args", args)])
    }

    fn sin_args() -> Valor {
        crate::json::objeto([])
    }

    /// El tope sale de los datos (nada de dormir tiempo real): escribir espera 120 s, leer 30 s.
    #[test]
    fn la_escritura_espera_120_s_y_la_lectura_30_s() {
        let remember = tool("remember", sin_args());
        let recall = tool("recall", sin_args());
        assert_eq!(
            tiempo_de_tool_call(&remember, false),
            Duration::from_secs(120)
        );
        assert_eq!(tiempo_de_tool_call(&recall, false), Duration::from_secs(30));
        let forget = tool("forget", sin_args());
        assert_eq!(
            tiempo_de_tool_call(&forget, false),
            Duration::from_secs(120)
        );
    }

    /// La primera llamada de la sesión nunca baja de 60 s, ni siquiera siendo lectura, y una
    /// escritura primera conserva sus 120 s.
    #[test]
    fn la_primera_llamada_conserva_su_margen() {
        let recall = tool("recall", sin_args());
        let remember = tool("remember", sin_args());
        assert_eq!(tiempo_de_tool_call(&recall, true), Duration::from_secs(60));
        assert_eq!(
            tiempo_de_tool_call(&remember, true),
            Duration::from_secs(120)
        );
    }

    /// Solo la primera `tool.call` consume el testigo; `hook.event` y los demás métodos no.
    #[test]
    fn el_testigo_de_primera_tool_se_consume_una_vez() {
        let testigo = AtomicBool::new(true);
        let recall = tool("recall", sin_args());
        assert_eq!(
            tiempo_del_contrato("admin.status", &sin_args(), &testigo),
            Duration::from_secs(30)
        );
        assert_eq!(
            tiempo_del_contrato("hook.event", &sin_args(), &testigo),
            Duration::from_secs(60)
        );
        assert!(testigo.load(Ordering::SeqCst));
        assert_eq!(
            tiempo_del_contrato("tool.call", &recall, &testigo),
            Duration::from_secs(60)
        );
        assert_eq!(
            tiempo_del_contrato("tool.call", &recall, &testigo),
            Duration::from_secs(30)
        );
    }

    /// Cliente y servicio piden la orden al MISMO dueño: en una raíz sin repositorio coinciden
    /// programa y argumentos (si uno compusiera la suya, divergirían).
    #[test]
    fn cliente_y_servicio_lanzan_lo_mismo_en_una_raiz_sin_repositorio() {
        let raiz = raiz_temporal("sin-repo", false);
        let opciones = Opciones::nuevas("x.db", TipoCliente::Cli);
        let plan = plan_para(&opciones, raiz.clone());
        let servicio = orden_del_producto(&raiz.to_string_lossy()).unwrap();
        let del_servicio: Vec<std::ffi::OsString> =
            servicio.elementos().map(std::ffi::OsString::from).collect();
        let mut del_cliente = vec![plan.programa.clone()];
        del_cliente.extend(plan.argumentos.clone());
        assert_eq!(del_cliente, del_servicio);
        assert_eq!(plan.directorio, raiz);
        assert_ne!(plan.programa, OsString::from("node"));
        std::fs::remove_dir_all(&raiz).unwrap();
    }

    /// Con el diario del actualizador ilegible el motivo que llega al cliente nombra la
    /// actualización interrumpida y la orden; sin problema en el diario, el motivo de siempre.
    #[test]
    fn el_motivo_sin_demonio_dice_la_actualizacion_interrumpida() {
        let raiz = raiz_temporal("motivo", false);
        let datos = Rutas::desde_raiz(&raiz).datos();
        std::fs::create_dir_all(&datos).unwrap();
        let p = Duration::from_millis(3000);
        assert_eq!(
            motivo_sin_demonio(&raiz, p),
            "el daemon no respondió en 3000 ms tras lanzarlo"
        );
        std::fs::write(crate::actualizador::diario::ruta_en(&datos), b"{ roto").unwrap();
        let motivo = motivo_sin_demonio(&raiz, p);
        assert!(motivo.contains("actualización interrumpida"), "{motivo}");
        assert!(motivo.contains("engram actualizar --recuperar"), "{motivo}");
        std::fs::remove_dir_all(&raiz).unwrap();
    }

    /// Un clon de desarrollo lanza también el ejecutable de su `bin/` (D-722; jamás `node`), y
    /// una orden forzada por las opciones manda sobre la de la raíz.
    #[test]
    fn con_repositorio_el_cliente_lanza_su_ejecutable_y_una_orden_forzada_manda() {
        let raiz = raiz_temporal("con-repo", true);
        let mut opciones = Opciones::nuevas("x.db", TipoCliente::Cli);
        let plan = plan_para(&opciones, raiz.clone());
        let exe = if cfg!(windows) {
            "engram.exe"
        } else {
            "engram"
        };
        assert_eq!(plan.programa, raiz.join("bin").join(exe).into_os_string());
        assert_eq!(plan.argumentos, vec![OsString::from("demonio")]);
        opciones.demonio_forzado = Some((
            OsString::from("prueba"),
            vec![OsString::from("hijo"), OsString::from("--exact")],
        ));
        let forzado = plan_para(&opciones, raiz.clone());
        assert_eq!(forzado.programa, OsString::from("prueba"));
        assert_eq!(
            forzado.argumentos,
            vec![OsString::from("hijo"), OsString::from("--exact")]
        );
        std::fs::remove_dir_all(&raiz).unwrap();
    }
}
