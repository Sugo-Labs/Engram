//! El estado de protocolo del bróker: peers, conexiones, sesiones, tratos y el panel, bajo un solo
//! cerrojo (es el bucle de eventos del `.mjs`), con lo común a todos los mensajes: envío, errores,
//! cierres, reparto por tipo, despedida de un peer y órdenes de la prueba. Lo propio de cada
//! mensaje vive en su dueño: `saludo` (3.8), `preguntas` (4.1 y 4.4) y `rele` (4.1).
//!
//! Enviar a una conexión no espera a nadie más que a su socket (con plazo de escritura).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use engram_motor::json::{escribir, leer, objeto, Objeto, Valor};

use super::forma::{campos, t, MapaEnOrden};
use super::panel::Panel;
use super::preguntas::{Pendiente, Trato};
use super::red::{Conexion, Red};
use super::saludo::Reto;
use super::sucesos::Sucesos;
use super::{Ajustes, Modo, Orden, VERSION};

/// Lo que el bróker sabe de una conexión WebSocket abierta.
pub struct Enchufe {
    pub reto: Option<Reto>,
    /// El `peer_id` una vez saludado.
    pub peer: Option<String>,
    /// Sin `hello` antes de este instante, se cierra con 4002 (una sola vez).
    pub sin_hello_hasta: Option<Instant>,
}

/// Un peer conectado y saludado.
#[derive(Clone)]
pub struct Peer {
    pub conexion: Arc<Conexion>,
    pub peer_id: String,
    pub node_id: String,
    pub owner: String,
    pub tenant: String,
    pub embedder_id: String,
    pub rele: bool,
    pub reautenticando: bool,
    /// Sin re-`hello` válido antes de este instante, se cierra con 4001.
    pub plazo_reauth: Option<Instant>,
}

/// Rol dentro de una sesión de relé: quien la abrió (`I`) o el otro (`R`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rol {
    I,
    R,
}

impl Rol {
    fn indice(self) -> usize {
        match self {
            Rol::I => 0,
            Rol::R => 1,
        }
    }
}

/// Una sesión de relé abierta (o cerrada con datos, en [`Estado::cerradas_con_datos`]).
#[derive(Clone)]
pub struct Sesion {
    pub ask_id: String,
    pub iniciador: String,
    pub respondedor: String,
    pub creada: Instant,
    tramas: [u64; 2],
    bytes: [u64; 2],
    /// Tramas `datos` del respondedor: la entrega que exige el `usage` de recibo (4.4).
    pub datos_de_r: u64,
}

impl Sesion {
    pub fn nueva(ask_id: &str, iniciador: &str, respondedor: &str) -> Sesion {
        Sesion {
            ask_id: ask_id.to_owned(),
            iniciador: iniciador.to_owned(),
            respondedor: respondedor.to_owned(),
            creada: Instant::now(),
            tramas: [0; 2],
            bytes: [0; 2],
            datos_de_r: 0,
        }
    }

    /// Cuenta una trama de `bytes` en el sentido de `rol` y dice si la sesión sigue dentro de sus
    /// topes (tramas, bytes y vida).
    pub fn contar(&mut self, rol: Rol, bytes: usize) -> bool {
        let i = rol.indice();
        self.tramas[i] += 1;
        self.bytes[i] += bytes as u64;
        self.tramas[i] <= super::MAX_TRAMAS_RELE_POR_SENTIDO
            && self.bytes[i] <= super::MAX_BYTES_RELE_POR_SENTIDO
            && self.creada.elapsed() <= super::VIDA_SESION_RELE
    }

    /// `{I, R}` de tramas o de bytes, para el suceso `relay_cerrado`.
    pub fn por_sentido(cuenta: [u64; 2]) -> Valor {
        objeto([
            ("I", Valor::Numero(cuenta[0] as f64)),
            ("R", Valor::Numero(cuenta[1] as f64)),
        ])
    }

    pub fn tramas(&self) -> [u64; 2] {
        self.tramas
    }

    pub fn bytes(&self) -> [u64; 2] {
        self.bytes
    }
}

/// Todo el estado del bróker y del panel. Ver la cabecera del módulo.
pub struct Estado {
    pub modo: Modo,
    pub plazo_reauth: Duration,
    pub panel: Panel,
    pub sucesos: Arc<Sucesos>,
    pub red: Arc<Red>,
    pub enchufes: HashMap<u64, Enchufe>,
    pub peers: MapaEnOrden<Peer>,
    pub pendientes: MapaEnOrden<Pendiente>,
    /// `${iniciador}:${sesion}` → sesión de relé.
    pub sesiones: MapaEnOrden<Sesion>,
    /// `${ask_id}|${from}` → trato de aval.
    pub tratos: HashMap<String, Trato>,
    /// Lo que retienen los modos que reordenan o truncan, por clave de sesión.
    pub retenidos: HashMap<String, Objeto>,
    pub alterados: HashSet<String>,
    /// Sesiones ya cerradas con algún `datos` del respondedor: el `usage` de recibo llega tras el
    /// acuse, cuando la sesión ya terminó, y 4.4 exige que hubo entrega. Se purgan pasada dos veces
    /// la vida de una pregunta (después ya no hay `pending` contra el que validar).
    pub cerradas_con_datos: VecDeque<(Sesion, Instant)>,
    /// `CaerEnDatos`: cuánto estará caído el bróker al ver el siguiente `datos`.
    pub caer_en_datos: Option<Duration>,
}

impl Estado {
    pub fn nuevo(ajustes: Ajustes, panel: Panel, sucesos: Arc<Sucesos>, red: Arc<Red>) -> Estado {
        Estado {
            modo: ajustes.modo,
            plazo_reauth: ajustes.plazo_reauth,
            panel,
            sucesos,
            red,
            enchufes: HashMap::new(),
            peers: MapaEnOrden::nuevo(),
            pendientes: MapaEnOrden::nuevo(),
            sesiones: MapaEnOrden::nuevo(),
            tratos: HashMap::new(),
            retenidos: HashMap::new(),
            alterados: HashSet::new(),
            cerradas_con_datos: VecDeque::new(),
            caer_en_datos: None,
        }
    }

    pub fn suceso(&self, evento: &str, datos: Valor) {
        self.sucesos.emitir(evento, datos);
    }

    /// Manda `{v, type, payload}` si la conexión sigue abierta (un cierre pedido ya no deja
    /// enviar, como el `readyState` de `ws`).
    pub fn enviar(&self, c: &Conexion, tipo: &str, payload: Valor) {
        let sobre = objeto([("v", t(VERSION)), ("type", t(tipo)), ("payload", payload)]);
        c.enviar(&escribir(&sobre).expect("JSON"));
    }

    /// El `peer_id` de la conexión, o `null` si aún no saludó.
    fn peer_de(&self, c: &Conexion) -> Valor {
        self.enchufes
            .get(&c.id)
            .and_then(|e| e.peer.as_deref())
            .map_or(Valor::Nulo, t)
    }

    pub fn error_a(&self, c: &Conexion, code: &str, message: Option<&str>) {
        self.suceso(
            "error_enviado",
            objeto([("a", self.peer_de(c)), ("code", t(code))]),
        );
        self.enviar(
            c,
            "error",
            campos([("code", Some(t(code))), ("message", message.map(t))]),
        );
    }

    pub fn relay_error(
        &self,
        c: &Conexion,
        sesion: Option<&Valor>,
        to: Option<&Valor>,
        code: &str,
    ) {
        self.suceso(
            "relay_error",
            campos([
                ("a", Some(self.peer_de(c))),
                ("code", Some(t(code))),
                ("sesion", sesion.cloned()),
            ]),
        );
        self.enviar(
            c,
            "relay_error",
            campos([
                ("sesion", sesion.cloned()),
                ("to", to.cloned()),
                ("code", Some(t(code))),
            ]),
        );
    }

    /// Pide el cierre con `code` (lo hace el hilo de la conexión: ver `red`).
    pub fn cerrar(&self, c: &Conexion, code: u16, motivo: &str) {
        self.suceso(
            "cierre_enviado",
            objeto([
                ("a", self.peer_de(c)),
                ("code", Valor::Numero(f64::from(code))),
                ("motivo", t(motivo)),
            ]),
        );
        c.pedir_cierre(code, motivo);
    }

    // -----------------------------------------------------------------------------------------
    // Vida de una conexión y reparto
    // -----------------------------------------------------------------------------------------

    /// La conexión se fue (con `code`, o 1006 si se cortó sin cierre): suceso y despedida.
    pub fn al_cerrar(&mut self, c: &Conexion, code: u16) {
        let peer = self.enchufes.remove(&c.id).and_then(|e| e.peer);
        self.suceso(
            "cierre",
            objeto([
                ("peer_id", peer.as_deref().map_or(Valor::Nulo, t)),
                ("code", Valor::Numero(f64::from(code))),
            ]),
        );
        if let Some(peer) = peer {
            self.despedida(&peer);
        }
    }

    /// Un mensaje binario: el contrato es de texto.
    pub fn binario(&self, c: &Conexion) {
        self.error_a(c, "bad_message", None);
    }

    /// Un mensaje de texto: sobre, `hello` obligatorio primero y reparto por tipo.
    pub fn mensaje(&mut self, c: &Arc<Conexion>, texto: &str) {
        let bytes = texto.len();
        let Ok(sobre) = leer(texto) else {
            return self.error_a(c, "bad_message", None);
        };
        // `typeof payload === 'object'` y no nulo: un objeto o una lista.
        let payload = sobre
            .campo("payload")
            .filter(|p| matches!(p, Valor::Objeto(_) | Valor::Lista(_)));
        let (Some(tipo), Some(p)) = (sobre.campo("type").and_then(Valor::como_texto), payload)
        else {
            return self.error_a(c, "bad_message", None);
        };
        let peer = self.enchufes.get(&c.id).and_then(|e| e.peer.clone());
        let Some(yo) = peer.and_then(|id| self.peers.obtener(&id).cloned()) else {
            if tipo != "hello" {
                self.error_a(c, "expected_hello", None);
                return self.cerrar(c, 4002, "expected_hello");
            }
            return self.saludo(c, p);
        };
        if yo.reautenticando && tipo != "hello" {
            return self.error_a(c, "reauth_required", None);
        }
        match tipo {
            "hello" if yo.reautenticando => self.saludo(c, p),
            "hello" => self.error_a(c, "unexpected", None),
            "ask" => self.pregunta(&yo, p),
            "match" => self.coincidencia(&yo, p),
            "relay" => self.relay(&yo, p, bytes),
            "usage" => self.consumo(&yo, p),
            _ => self.error_a(c, "bad_message", None),
        }
    }

    /// Un peer se va: `par_desconectado` al otro extremo de cada sesión suya y fuera de todo.
    fn despedida(&mut self, peer_id: &str) {
        let Some(peer) = self.peers.quitar(peer_id) else {
            return;
        };
        for clave in self.sesiones.claves() {
            let Some(s) = self.sesiones.obtener(&clave) else {
                continue;
            };
            if s.iniciador != peer_id && s.respondedor != peer_id {
                continue;
            }
            let otro = if s.iniciador == peer_id {
                &s.respondedor
            } else {
                &s.iniciador
            };
            if let Some(otro) = self.peers.obtener(otro) {
                let sesion = t(clave.rsplit(':').next().unwrap_or(""));
                self.relay_error(
                    &otro.conexion,
                    Some(&sesion),
                    Some(&t(&otro.peer_id)),
                    "par_desconectado",
                );
            }
            self.cerrar_sesion(&clave, "par_desconectado");
        }
        for ask_id in self.pendientes.claves() {
            let Some(pend) = self.pendientes.obtener_mut(&ask_id) else {
                continue;
            };
            if pend.asker_id == peer_id {
                self.pendientes.quitar(&ask_id);
            } else if pend.esperados.remove(peer_id) {
                let asker_id = pend.asker_id.clone();
                if let Some(asker) = self.peers.obtener(&asker_id) {
                    let no_offer = objeto([
                        ("ask_id", t(&ask_id)),
                        ("peer_id", t(peer_id)),
                        ("owner", t(&peer.owner)),
                    ]);
                    self.enviar(&asker.conexion, "no_offer", no_offer);
                }
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Órdenes
    // -----------------------------------------------------------------------------------------

    /// Una orden de la prueba.
    pub fn ordenar(&mut self, orden: Orden) {
        let nombre = |n: &str| objeto([("nombre", t(n))]);
        match orden {
            Orden::Caer(d) => self.caer(d),
            Orden::Rechazar(d) => {
                self.red.rechazar(d);
                self.suceso("orden", nombre("rechazar"));
            }
            Orden::CaerEnDatos(d) => {
                self.caer_en_datos = Some(d);
                self.suceso("orden", nombre("caer_en_datos"));
            }
            Orden::Reauth => {
                for peer_id in self.peers.claves() {
                    self.pedir_reauth(&peer_id);
                }
            }
            Orden::Revocar(node_id) => {
                self.panel.revocar(&node_id);
                let revocados: Vec<Arc<Conexion>> = self
                    .peers
                    .valores()
                    .filter(|p| p.node_id == node_id)
                    .map(|p| Arc::clone(&p.conexion))
                    .collect();
                for c in revocados {
                    self.cerrar(&c, 4003, "revocado");
                }
                self.suceso(
                    "orden",
                    objeto([("nombre", t("revocar")), ("node_id", t(&node_id))]),
                );
            }
            Orden::RotarClave => {
                let kid = self.panel.rotar_clave();
                self.suceso(
                    "orden",
                    objeto([("nombre", t("rotar_clave")), ("kid", t(&kid))]),
                );
            }
        }
    }

    /// El bróker se cae `d`: corta todas las conexiones, deja de escuchar y vuelve en el MISMO
    /// puerto (lo hace el aceptador de `red`, que deja el suceso `levantado`).
    pub fn caer(&mut self, d: Duration) {
        self.suceso(
            "caido",
            objeto([("ms", Valor::Numero(d.as_millis() as f64))]),
        );
        self.red.caer(d);
    }
}
