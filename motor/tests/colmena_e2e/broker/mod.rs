//! El bróker de prueba LOCAL de la Colmena (especificación del relé, 7.3) con su panel falso,
//! dentro del proceso de las pruebas: el sustituto en Rust de `tests/datos/broker_de_prueba.mjs`
//! (D-369: en la 5.0 Node sale del repositorio).
//!
//! Es un DECORADO, no un oráculo: no se compara nada con él; da al nodo de Rust con quién hablar.
//! Dos servidores en 127.0.0.1 con puerto 0 (el sistema elige):
//! - el BRÓKER WebSocket (`red`, sobre el lado servidor de `engram_motor::red::websocket`): contrato
//!   0.6.0 con las validaciones de 4.1 (relación de pregunta, forma, topes por sesión), 4.4 (`usage`
//!   validado) y el reto de 3.8 (prueba de posesión verificada de verdad con la clave `cnf.pem` del
//!   carnet). Lo que hace con cada mensaje vive en `estado` (presencia, preguntas, tratos, órdenes)
//!   y en `rele` (enrutado de sesiones y modos hostiles);
//! - el PANEL falso (`panel`, sobre `engram_motor::red::http::servidor`): alta (`redeem`),
//!   renovación del carnet por prueba de posesión (`carnet/refresh`, 403 si el nodo está revocado) y
//!   JWKS.
//!
//! Por qué los dos juntos: el bróker verifica los carnets con la clave del panel, y una rotación de
//! esa clave ([`Orden::RotarClave`]) tiene que verse a la vez en los dos lados.
//!
//! El bróker es OPACO al relé, como el real: no sabe nada de Noise ni del contenido; solo enruta.
//! Lo único que comparte con el nodo (el mensaje de la prueba de posesión de 3.8 y los parámetros
//! de 4.2) se escribe AQUÍ con sus literales a propósito: un verificador que usa la misma función
//! (o la misma constante) que el firmante no detecta un cambio en ella.
//!
//! Hilos (código de pruebas, pero con la disciplina del producto): uno de aceptación, uno por
//! conexión WebSocket y los del servidor HTTP del panel. Lo que en Node atendía un único bucle de
//! eventos pasa aquí bajo UN cerrojo (`Estado`), con el mismo orden y la misma atomicidad. Cada
//! cima de hilo captura su pánico y lo deja como suceso `panico`, que hace fallar la prueba al
//! soltar el [`Broker`]. Soltarlo corta todas las conexiones, para todo y lo une con plazo: ningún
//! hilo ni puerto sobrevive a su prueba.
//!
//! Salida: los mismos sucesos JSON que el `.mjs` escribía por stdout (`{"evento":...,"t":...}`),
//! en una lista que la prueba espera con plazo. Órdenes: [`Orden`] (antes, líneas por stdin).

mod estado;
mod forma;
mod panel;
mod preguntas;
mod red;
mod rele;
mod saludo;
mod sucesos;

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use engram_motor::json::{objeto, Valor};
use engram_motor::red::http::servidor::{LimitesServidor, ServidorHttp};
use engram_motor::sincro::bloquear;

use super::{texto, PLAZO};
use estado::Estado;
use panel::{ManejadorDelPanel, Panel};
use red::Red;
use sucesos::Sucesos;

// ---------------------------------------------------------------------------------------------
// Parámetros del contrato (4.2), con sus literales (ver la cabecera)
// ---------------------------------------------------------------------------------------------

const VERSION: &str = "0.6.0";
const TOPE_TRAMA_RELE: usize = 98_304;
const MAX_PAYLOAD_WS: usize = 131_072;
const MAX_DIMENSIONES_ASK: usize = 4096;
const MAX_SESIONES_RELE_POR_PEER: usize = 32;
const MAX_TRAMAS_RELE_POR_SENTIDO: u64 = 64;
const MAX_BYTES_RELE_POR_SENTIDO: u64 = 1_048_576;
const VIDA_SESION_RELE: Duration = Duration::from_millis(65_000);
const ASK_TTL: Duration = Duration::from_millis(60_000);
const PLAZO_HELLO: Duration = Duration::from_millis(10_000);
const VENTANA_AVAL_BROKER: Duration = Duration::from_millis(330_000);
const ETIQUETA_HELLO: &[u8] = b"colmena-hello/1\0";
const CAPACIDAD_RELE: &str = "relay/1";
const ISS: &str = "colmena-panel";
const AUD: &str = "colmena-broker";

/// Cuánto espera el soltado del bróker a que terminen sus hilos (ya con las conexiones cortadas,
/// terminan en milisegundos; el tope solo cubre una máquina muy cargada).
const ESPERA_DE_HILOS: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------------------------------------
// Ajustes, modos y órdenes
// ---------------------------------------------------------------------------------------------

/// El modo del bróker (7.3): honrado o hostil de una forma concreta cada uno.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modo {
    /// El bróker que cumple el contrato.
    Honesto,
    /// Intercambia los dos primeros `datos` del respondedor.
    Reordena,
    /// Entrega dos veces cada `datos` del respondedor.
    Duplica,
    /// Retiene siempre el último `datos` del respondedor (la entrega nunca termina).
    Trunca,
    /// Cambia un bit del primer `datos` del respondedor.
    Altera,
    /// Se traga la apertura y contesta un `aborto` en nombre del respondedor.
    InventaAborto,
    /// Quita del mensaje 1 la suite que el iniciador usó.
    Degrada,
    /// Suma 0,5 a la primera dimensión del vector del `probe`.
    CambiaVector,
    /// Atribuye las ofertas a un dueño falso.
    OwnerFalso,
    /// Reenvía los `relay` sin `from`.
    SinFrom,
    /// Junta peers de tenants distintos y abre sesiones sin pregunta de por medio.
    RutaCruzada,
    /// No reenvía el `ask_tag` en el `probe`.
    SinAskTag,
    /// Bróker laxo: no aplica el tope de trama e infla el mensaje 2 del apretón por encima de él.
    Infla,
    /// Tras el `welcome` no lee nada más (ni mensajes ni el cierre), como un proceso colgado con
    /// la conexión TCP abierta.
    Mudo,
}

/// Con qué se lanza el bróker (eran los argumentos de línea de órdenes del `.mjs`).
#[derive(Debug, Clone, Copy)]
pub struct Ajustes {
    /// Modo del bróker.
    pub modo: Modo,
    /// Plazo del re-`hello` tras un `reauth` (30 s).
    pub plazo_reauth: Duration,
    /// Vida de los carnets que emite el panel, en segundos (1800).
    pub ttl_carnet_s: i64,
}

impl Default for Ajustes {
    fn default() -> Ajustes {
        Ajustes {
            modo: Modo::Honesto,
            plazo_reauth: Duration::from_millis(30_000),
            ttl_carnet_s: 1800,
        }
    }
}

/// Órdenes al bróker en marcha (eran líneas por la entrada estándar del `.mjs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Orden {
    /// Se cae: corta todas las conexiones, deja de escuchar y vuelve pasado el plazo en el MISMO
    /// puerto.
    Caer(Duration),
    /// Rechaza en el acto toda conexión nueva durante el plazo (y corta las vivas): un fallo de
    /// conexión INMEDIATO. Con el puerto cerrado (`Caer`), Windows tarda unos 2 s en dar por
    /// rechazado un `connect` al bucle local, y eso taparía si el nodo respeta el backoff.
    Rechazar(Duration),
    /// Se cae ([`Orden::Caer`]) al ver el siguiente `datos`, sin reenviarlo.
    CaerEnDatos(Duration),
    /// Pide re-autenticación a todos los peers (reto nuevo y plazo).
    Reauth,
    /// Revoca el nodo: el panel contestará 403 a su renovación y su conexión se cierra con 4003.
    Revocar(String),
    /// El panel estrena clave de firma (la anterior sigue en el JWKS).
    RotarClave,
}

// ---------------------------------------------------------------------------------------------
// El núcleo compartido y la fachada
// ---------------------------------------------------------------------------------------------

/// Lo que comparten los hilos del bróker y del panel.
struct Nucleo {
    /// Todo el estado de protocolo bajo un cerrojo: el bucle de eventos de Node, serializado.
    estado: Mutex<Estado>,
    red: Arc<Red>,
    sucesos: Arc<Sucesos>,
}

impl Nucleo {
    /// Núcleo con el panel y el estado de protocolo; `puerto_broker` solo lo usa la red del
    /// bróker de prueba (el [`PanelFalso`] pasa 0: no tiene red de WebSocket).
    fn nuevo(ajustes: Ajustes, puerto_broker: u16) -> Arc<Nucleo> {
        let sucesos = Arc::new(Sucesos::nuevo());
        let red = Arc::new(Red::nueva(puerto_broker));
        let estado = Estado::nuevo(
            ajustes,
            Panel::nuevo(ajustes.ttl_carnet_s),
            Arc::clone(&sucesos),
            Arc::clone(&red),
        );
        Arc::new(Nucleo {
            estado: Mutex::new(estado),
            red,
            sucesos,
        })
    }
}

/// El servidor HTTP del panel falso sobre `nucleo` (puerto 0). Dueño único de su arranque: lo usan
/// el [`Broker`] y el [`PanelFalso`] solo.
fn servidor_del_panel(nucleo: &Arc<Nucleo>) -> ServidorHttp {
    ServidorHttp::iniciar(
        0,
        LimitesServidor::default(),
        Arc::new(ManejadorDelPanel(Arc::clone(nucleo))),
    )
    .expect("servidor del panel falso")
}

/// Quien puede dar de alta nodos: tiene un panel falso al que apuntar. Lo implementan el [`Broker`]
/// (panel y bróker de prueba juntos) y el [`PanelFalso`] (solo el panel, para probar contra otro
/// bróker, el real de Node).
pub trait ConPanel {
    /// URL base del panel falso.
    fn url_panel(&self) -> String;
}

impl ConPanel for Broker {
    fn url_panel(&self) -> String {
        Broker::url_panel(self)
    }
}

/// SOLO el panel falso (alta, renovación y JWKS), sin bróker de prueba: para cruzar nodos reales
/// con un bróker ajeno que valida los carnets contra el JWKS de este panel. Mismas rutas, mismas
/// claves y mismos carnets que dentro del [`Broker`]; soltarlo lo para (con el aviso de pánicos).
pub struct PanelFalso {
    nucleo: Arc<Nucleo>,
    panel: Option<ServidorHttp>,
    puerto: u16,
}

impl PanelFalso {
    /// Lanza el panel con los ajustes por defecto (carnets de 1800 s); ya escucha al volver.
    pub fn lanzar() -> PanelFalso {
        let nucleo = Nucleo::nuevo(Ajustes::default(), 0);
        let panel = servidor_del_panel(&nucleo);
        let puerto = panel.puerto();
        PanelFalso {
            nucleo,
            panel: Some(panel),
            puerto,
        }
    }

    /// URL del JWKS del panel: lo que un bróker real recibe en `BROKER_PANEL_JWKS_URL`.
    pub fn url_jwks(&self) -> String {
        format!("{}/api/v1/jwks", ConPanel::url_panel(self))
    }
}

impl ConPanel for PanelFalso {
    fn url_panel(&self) -> String {
        format!("http://127.0.0.1:{}", self.puerto)
    }
}

impl Drop for PanelFalso {
    fn drop(&mut self) {
        drop(self.panel.take());
        if std::thread::panicking() {
            return;
        }
        let panicos = self.nucleo.sucesos.de("panico");
        assert!(panicos.is_empty(), "pánico en el panel falso: {panicos:?}");
    }
}

/// El bróker de prueba con su panel falso, en marcha. Soltarlo lo para todo.
pub struct Broker {
    nucleo: Arc<Nucleo>,
    aceptador: Option<JoinHandle<()>>,
    // `Option` para cerrarlo en `drop` ANTES de comprobar los pánicos de sus hilos.
    panel: Option<ServidorHttp>,
    puerto_broker: u16,
    puerto_panel: u16,
}

impl Broker {
    /// Lanza el bróker honrado con los ajustes por defecto.
    pub fn lanzar() -> Broker {
        Broker::con(Ajustes::default())
    }

    /// Lanza el bróker en `modo` con el resto de ajustes por defecto.
    pub fn en_modo(modo: Modo) -> Broker {
        Broker::con(Ajustes {
            modo,
            ..Ajustes::default()
        })
    }

    /// Lanza el bróker con `ajustes`: los dos servidores ya escuchan al volver.
    pub fn con(ajustes: Ajustes) -> Broker {
        let (oyente, puerto_broker) = red::escuchar(0).expect("puerto del bróker");
        let nucleo = Nucleo::nuevo(ajustes, puerto_broker);
        let panel = servidor_del_panel(&nucleo);
        let puerto_panel = panel.puerto();
        let aceptador = red::arrancar(Arc::clone(&nucleo), oyente);
        nucleo.sucesos.emitir(
            "listo",
            objeto([
                ("puerto_broker", Valor::Numero(f64::from(puerto_broker))),
                ("puerto_panel", Valor::Numero(f64::from(puerto_panel))),
            ]),
        );
        Broker {
            nucleo,
            aceptador: Some(aceptador),
            panel: Some(panel),
            puerto_broker,
            puerto_panel,
        }
    }

    /// URL WebSocket del bróker.
    pub fn url_broker(&self) -> String {
        format!("ws://127.0.0.1:{}/", self.puerto_broker)
    }

    /// URL base del panel falso.
    pub fn url_panel(&self) -> String {
        format!("http://127.0.0.1:{}", self.puerto_panel)
    }

    /// Ejecuta una orden (deja su suceso `orden`, como el `.mjs`, salvo `Caer` y `Reauth`).
    pub fn orden(&self, orden: Orden) {
        bloquear(&self.nucleo.estado).ordenar(orden);
    }

    /// Espera hasta que la lista de sucesos cumpla `cond` o venza `plazo`.
    pub fn esperar(&self, plazo: Duration, cond: impl Fn(&[Valor]) -> bool) -> bool {
        self.nucleo.sucesos.esperar(plazo, cond)
    }

    /// Espera a que haya al menos `n` sucesos `evento` que cumplan `filtro`.
    pub fn esperar_n(&self, n: usize, evento: &str, filtro: impl Fn(&Valor) -> bool) -> bool {
        self.esperar(PLAZO, |s| {
            s.iter()
                .filter(|v| texto(v, "evento") == evento && filtro(v))
                .count()
                >= n
        })
    }

    /// Espera un `relay` de `de` en la fase `fase` con el código `code` (vacío: cualquiera).
    pub fn esperar_relay(&self, de: &str, fase: &str, code: &str) -> bool {
        self.esperar_n(1, "relay", |v| es_relay(v, de, fase, code))
    }

    /// Copia de los sucesos `evento` hasta ahora.
    pub fn sucesos_de(&self, evento: &str) -> Vec<Valor> {
        self.nucleo.sucesos.de(evento)
    }

    /// Cuántos `relay` mandó `de` en la fase `fase` con el código `code` (vacío: cualquiera).
    pub fn relays(&self, de: &str, fase: &str, code: &str) -> usize {
        self.sucesos_de("relay")
            .iter()
            .filter(|v| es_relay(v, de, fase, code))
            .count()
    }

    /// Los `usage` que recibió el bróker de `de`, con su veredicto.
    pub fn usos_de(&self, de: &str) -> Vec<Valor> {
        self.sucesos_de("usage")
            .into_iter()
            .filter(|v| texto(v, "de") == de)
            .collect()
    }
}

/// ¿Es `v` un suceso `relay` de `de` en `fase` con el código `code` (vacío: cualquiera)?
fn es_relay(v: &Valor, de: &str, fase: &str, code: &str) -> bool {
    texto(v, "de") == de
        && texto(v, "fase") == fase
        && (code.is_empty() || texto(v, "code") == code)
}

impl Drop for Broker {
    fn drop(&mut self) {
        // Corta todas las conexiones (sus hilos lo ven en su siguiente vuelta, acotada) y para el
        // aceptador; luego une todo con plazo y cierra el panel.
        self.nucleo.red.parar();
        let limite = Instant::now() + ESPERA_DE_HILOS;
        let mut hilos = self.nucleo.red.hilos();
        hilos.extend(self.aceptador.take());
        let colgados = hilos
            .into_iter()
            .map(|h| red::unir_antes_de(h, limite))
            .filter(|unido| !unido)
            .count();
        drop(self.panel.take());
        if std::thread::panicking() {
            return;
        }
        let panicos = self.sucesos_de("panico");
        assert!(
            panicos.is_empty(),
            "pánico en el bróker de prueba: {panicos:?}"
        );
        assert_eq!(colgados, 0, "hilos del bróker sin terminar al soltarlo");
    }
}
