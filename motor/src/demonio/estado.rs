//! Estado compartido del demonio: todo lo que los hilos de conexión, el aceptador y el
//! temporizador necesitan ver, en una sola estructura detrás de un `Arc`.
//!
//! Qué vive aquí (la sección 5 de la especificación del demonio): el registro, el testigo, el
//! almacén, las conexiones, las sesiones, los oídos, los accesos del panel, el puente con la Colmena,
//! el temporizador de descarga, el reloj de toques con su temporizador, el retejido del grafo con el
//! suyo, la cola de las medidas de los turnos y los contadores de actividad. Cada pieza tiene su módulo y su cerrojo propio; esta
//! estructura solo las reúne y guarda las banderas del ciclo de vida. No hay un cerrojo global: dos
//! conexiones no se bloquean entre sí salvo en el instante de tocar el mismo mapa.
//!
//! Por qué `Estado` no deriva `Debug`: contiene el testigo de autenticación, que no debe poder
//! acabar en un registro ni en un mensaje de error por un `{:?}` descuidado.
//!
//! Puerta pública: [`Estado`], [`GuardaPeticion`], [`GuardaDespacho`].

use super::accesos::AccesosDelPanel;
use super::base_datos::BaseDelDemonio;
use super::colmena::ColmenaDelDemonio;
use super::conexiones::Conexiones;
use super::medidas::ColaDeMedidas;
use super::metodos::evento::medir_turno;
use super::oidos::RegistroOidos;
use super::opciones::Opciones;
use super::registro::Registro;
use super::reloj_toques::Reloj;
use super::retejido::Seguimiento;
use super::sesiones::Sesiones;
use super::temporizador::Temporizador;
use super::testigo::Testigo;
use crate::compat_js::ahora_ms;
use crate::error::ErrorDemonio;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::sync::mpsc::SyncSender;
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// Estado compartido de un demonio en marcha.
pub struct Estado {
    /// Opciones con las que arrancó.
    pub opciones: Opciones,
    /// Registro (`daemon.log`). En `Arc` para que un hilo suelto (la comprobación de versión) pueda
    /// dejar la causa de su pánico sin retener el estado entero.
    pub registro: Arc<Registro>,
    testigo: Testigo,
    /// Instante de arranque (ms), para `admin.status.uptime_ms`.
    pub inicio_ms: i64,
    /// Almacén abierto en escritura: la única puerta de los manejadores a los datos.
    pub base: BaseDelDemonio,
    /// Conexiones vivas.
    pub conexiones: Conexiones,
    /// Sesiones por `session_id`.
    pub sesiones: Sesiones,
    /// Oídos registrados.
    pub oidos: RegistroOidos,
    /// Vales de apertura y sesiones del panel REST.
    pub accesos: AccesosDelPanel,
    /// El puente con la Colmena: el único que crea su enlace, lo para y le habla.
    pub colmena: ColmenaDelDemonio,
    pub(super) temporizador: Temporizador,
    /// Lógica del reloj de toques (sus filas aparcadas): ver [`super::toques`].
    pub(super) reloj: Reloj,
    /// Temporizador del reloj de toques, armado a la próxima hora de despertar.
    pub(super) temporizador_toques: Temporizador,
    /// Qué se sabe del grafo entre revisiones: ver [`super::retejido`].
    pub(super) grafo: Mutex<Seguimiento>,
    /// Temporizador de las revisiones del grafo; en su hilo se hace también el retejido.
    pub(super) temporizador_grafo: Temporizador,
    /// Las medidas de los turnos que quedan por hacer, con su hilo: ver [`super::medidas`].
    pub(super) medidas: ColaDeMedidas,
    pub(super) sin_clientes_desde: Mutex<Option<i64>>,
    /// Despachos (`tool.call`, `hook.event`) en marcha y medidas de turnos por hacer: mientras no
    /// baje a 0 el temporizador no descarga nada.
    pub(super) despachos_en_vuelo: Arc<AtomicUsize>,
    /// Peticiones de cualquier método en marcha: el apagado espera a que bajen a 0.
    peticiones_en_curso: AtomicUsize,
    apagando: AtomicBool,
    /// Cola de UNA petición de apagado (ver [`Estado::solicitar_cierre`]).
    cierre: SyncSender<String>,
    /// Puerto del panel REST si está en marcha (0: apagado). Lo anota quien lo arranca y lo lee
    /// `admin.status`; un puerto real nunca es 0 (con puerto 0 el sistema asigna uno).
    rest_puerto: AtomicU16,
}

/// Marca de una petición en marcha (RAII: baja el contador también si el manejador entra en pánico).
pub struct GuardaPeticion<'a>(&'a AtomicUsize);

impl Drop for GuardaPeticion<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Marca de un despacho de `tool.call` o `hook.event` en marcha (RAII). Es dueña de su referencia al
/// contador para poder viajar con una medida a la cola, más allá del turno que la encargó.
pub struct GuardaDespacho(Arc<AtomicUsize>);

impl GuardaDespacho {
    /// Apunta un despacho en `contador`; lo baja al soltarse.
    pub(super) fn nueva(contador: &Arc<AtomicUsize>) -> Self {
        contador.fetch_add(1, Ordering::SeqCst);
        Self(Arc::clone(contador))
    }
}

impl Drop for GuardaDespacho {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Registrador de la causa de un pánico del hilo de un temporizador: toma el estado por la
/// referencia débil del ciclo (ver `Estado::nuevo`) para no retenerlo.
///
/// Auditoría 09/12, M1-02: el pánico de la acción se capturaba y se descartaba; el registro solo
/// guardaba lo que escribía el gancho de pánico.
fn registrar_caida(
    enlace: &Arc<OnceLock<Weak<Estado>>>,
    cual: &'static str,
) -> impl Fn(&str) + Send + 'static {
    let enlace = Arc::clone(enlace);
    move |causa| {
        if let Some(estado) = enlace.get().and_then(Weak::upgrade) {
            estado.log(&format!(
                "[engramd] pánico en el temporizador de {cual}: {causa}"
            ));
        }
    }
}

impl Estado {
    /// Reúne el estado. `cierre` es por donde `admin.shutdown` (o una señal) pide el apagado al
    /// hilo que espera ([`super::Demonio::esperar_cierre`]); basta con capacidad 1.
    ///
    /// # Errors
    ///
    /// [`ErrorDemonio::Arranque`] si no se puede crear uno de sus hilos.
    pub(super) fn nuevo(
        opciones: Opciones,
        registro: Registro,
        testigo: Testigo,
        base: BaseDelDemonio,
        cierre: SyncSender<String>,
    ) -> Result<Arc<Self>, ErrorDemonio> {
        // El temporizador llama a `ejecutar_descarga` del propio estado, que a su vez lo posee:
        // se rompe el ciclo con una referencia DÉBIL que se rellena justo después de crear el
        // `Arc`. Así el estado puede morir aunque el hilo del temporizador siga un instante vivo.
        let enlace: Arc<OnceLock<Weak<Estado>>> = Arc::new(OnceLock::new());
        let para_hilo = Arc::clone(&enlace);
        let temporizador = Temporizador::iniciar(
            "engram-demonio-descarga",
            move || {
                if let Some(estado) = para_hilo.get().and_then(Weak::upgrade) {
                    estado.ejecutar_descarga();
                }
            },
            registrar_caida(&enlace, "descarga"),
        )
        .map_err(|e| {
            ErrorDemonio::Arranque(format!("no se pudo crear el hilo del temporizador: {e}"))
        })?;
        // El del reloj de toques, con el mismo enlace débil: al vencer dispara y se rearma.
        let para_toques = Arc::clone(&enlace);
        let temporizador_toques = Temporizador::iniciar(
            "engram-demonio-toques",
            move || {
                if let Some(estado) = para_toques.get().and_then(Weak::upgrade) {
                    estado.vencer_toques();
                }
            },
            registrar_caida(&enlace, "reloj de toques"),
        )
        .map_err(|e| {
            ErrorDemonio::Arranque(format!("no se pudo crear el hilo del reloj de toques: {e}"))
        })?;
        // El del retejido del grafo, con el mismo enlace débil: al vencer revisa y se rearma.
        let para_grafo = Arc::clone(&enlace);
        let temporizador_grafo = Temporizador::iniciar(
            "engram-demonio-grafo",
            move || {
                if let Some(estado) = para_grafo.get().and_then(Weak::upgrade) {
                    estado.vencer_retejido();
                }
            },
            registrar_caida(&enlace, "retejido del grafo"),
        )
        .map_err(|e| {
            ErrorDemonio::Arranque(format!(
                "no se pudo crear el hilo del retejido del grafo: {e}"
            ))
        })?;
        // El de las medidas de los turnos, con el mismo enlace débil.
        let para_medir = Arc::clone(&enlace);
        let para_anotar = Arc::clone(&enlace);
        let medidas = ColaDeMedidas::iniciar(
            move |medida, puede_escribir| match para_medir.get().and_then(Weak::upgrade) {
                Some(estado) => medir_turno(&estado, medida, puede_escribir),
                None => Err("el demonio ya no está".to_string()),
            },
            move |causa| {
                if let Some(estado) = para_anotar.get().and_then(Weak::upgrade) {
                    estado.log(&format!("[engram hook] log fallo: {causa}"));
                }
            },
        )
        .map_err(|e| {
            ErrorDemonio::Arranque(format!(
                "no se pudo crear el hilo de las medidas de los turnos: {e}"
            ))
        })?;
        let colmena = ColmenaDelDemonio::nuevo(&opciones);
        let estado = Arc::new(Self {
            opciones,
            registro: Arc::new(registro),
            testigo,
            inicio_ms: ahora_ms(),
            base,
            conexiones: Conexiones::new(),
            sesiones: Sesiones::new(),
            oidos: RegistroOidos::new(),
            accesos: AccesosDelPanel::default(),
            colmena,
            temporizador,
            reloj: Reloj::new(),
            temporizador_toques,
            grafo: Mutex::default(),
            temporizador_grafo,
            medidas,
            sin_clientes_desde: Mutex::new(None),
            despachos_en_vuelo: Arc::new(AtomicUsize::new(0)),
            peticiones_en_curso: AtomicUsize::new(0),
            apagando: AtomicBool::new(false),
            cierre,
            rest_puerto: AtomicU16::new(0),
        });
        // `set` solo falla si ya estaba relleno, y acaba de crearse vacío.
        let _ = enlace.set(Arc::downgrade(&estado));
        Ok(estado)
    }

    /// Anota el puerto en el que escucha el panel REST (`admin.status.http`). `None` lo da por apagado.
    pub fn anotar_rest(&self, puerto: Option<u16>) {
        self.rest_puerto
            .store(puerto.unwrap_or(0), Ordering::SeqCst);
    }

    /// Puerto del panel REST, si está en marcha.
    pub fn puerto_rest(&self) -> Option<u16> {
        match self.rest_puerto.load(Ordering::SeqCst) {
            0 => None,
            p => Some(p),
        }
    }

    /// Testigo de este arranque (clave del HMAC del saludo).
    pub(super) fn testigo(&self) -> &Testigo {
        &self.testigo
    }

    /// ¿Hay un apagado en curso?
    pub fn apagando(&self) -> bool {
        self.apagando.load(Ordering::SeqCst)
    }

    /// Marca el inicio del apagado; devuelve `false` si ya estaba en curso (reentrada: dos
    /// señales o una señal más `admin.shutdown` no duplican la limpieza).
    pub(super) fn empezar_apagado(&self) -> bool {
        !self.apagando.swap(true, Ordering::SeqCst)
    }

    /// Pide el apagado al hilo que espera, sin bloquear nunca a quien lo pide.
    ///
    /// La cola es de capacidad 1 (rust.md B.3, auditoría 09/12, M1-14): antes era ilimitada y
    /// cada `admin.shutdown` o señal repetida se acumulaba sin que nadie la fuera a leer.
    pub fn solicitar_cierre(&self, motivo: String) {
        // Llena: ya hay un apagado pedido y gana el primer motivo. Sin receptor: el demonio ya se
        // apagó. En los dos casos no queda nada que pedir.
        let _ = self.cierre.try_send(motivo);
    }

    /// Apunta una petición en marcha; baja al soltar la guarda.
    pub fn peticion(&self) -> GuardaPeticion<'_> {
        self.peticiones_en_curso.fetch_add(1, Ordering::SeqCst);
        GuardaPeticion(&self.peticiones_en_curso)
    }

    /// Apunta un despacho de herramienta u evento en marcha; baja al soltar la guarda.
    pub fn despacho(&self) -> GuardaDespacho {
        GuardaDespacho::nueva(&self.despachos_en_vuelo)
    }

    /// Peticiones en marcha ahora mismo.
    pub fn peticiones_en_curso(&self) -> usize {
        self.peticiones_en_curso.load(Ordering::SeqCst)
    }

    /// Escribe en el registro. Antes, los avisos pendientes de valores de configuración que el
    /// catálogo no admite ([`crate::config::drenar_avisos`]): el demonio vive mucho y lee parte de
    /// la configuración tarde, así que los drena con cada línea en vez de una sola vez al salir.
    pub fn log(&self, mensaje: &str) {
        for aviso in crate::config::drenar_avisos() {
            self.registro.escribir(&aviso);
        }
        self.registro.escribir(mensaje);
    }
}
