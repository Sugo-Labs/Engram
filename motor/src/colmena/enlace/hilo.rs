//! El cuerpo del hilo de la Colmena: la vuelta (esperar, atender órdenes, vencimientos,
//! publicar), la traducción entre el WebSocket y el núcleo y la ejecución de las órdenes de la
//! reconexión. Todo lo que hay aquí corre en UN hilo y es su único dueño (ver la cabecera del
//! módulo para el porqué de cómo se despierta y cómo se apaga).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::credencial::CredencialDelNodo;
use super::tiempo::Tiempo;
use super::{
    AnfitrionDelEnlace, Compartido, ConfigDelEnlace, ContadoresDelEnlace, OrdenAlEnlace,
    PiezasDelEnlace, RENOVACION_PROACTIVA,
};
use crate::cifra::Jwks;
use crate::colmena::carnet::{CausaDeFallo, VidaExigida, VIDA_MINIMA_DE_FIRMA};
use crate::colmena::inyeccion::AzarDelSistema;
use crate::colmena::nodo::{
    linea_de_registro, AzarCriptografico, Consulta, ContextoDelNodo, Entrada, IdDeRespuesta,
    MotivoDeCierreLocal, NucleoNodo, ResultadoDelAval, Salida, SucesoDelNodo,
};
use crate::colmena::pares::{OrigenDeJwks, VerificadorDePares};
use crate::colmena::protocolo::{leer_sobre, milisegundos};
use crate::colmena::reconexion::{
    DatosDeConexion, FalloDeResolucion, IdNodo, Orden, Reconexion, Suceso,
};
use crate::colmena::seccion::ResultadoDelAsker;
use crate::json::Valor;
use crate::red::websocket::{CodigoCierre, Lectura, WebSocket};
use crate::red::{Conexion, Url};
use crate::sincro::bloquear;

/// Órdenes que se atienden como mucho por vuelta (5.2): el resto espera a la siguiente, para que
/// una ráfaga de órdenes no deje sin leer el socket.
const ORDENES_POR_VUELTA: usize = 32;

/// Entradas encadenadas que puede producir una sola (una `Emparejar` produce una `Emparejado`, que
/// no produce más): el tope solo existe para que un fallo de lógica no sea un bucle sin fin.
const MAX_ENTRADAS_ENCADENADAS: usize = 256;

/// Sucesos encadenados de la reconexión en una sola llamada (cada fase produce como mucho el
/// suceso de la siguiente: resolver, crear, conectar).
const MAX_SUCESOS_ENCADENADOS: usize = 16;

/// Sin socket, cuánto se duerme como mucho en la cola si no hay ningún temporizador.
const ESPERA_SIN_SOCKET: Duration = Duration::from_secs(1);

/// Cada cuánto se publica la instantánea aunque no haya pasado nada (lo continuo se lee).
const PUBLICAR_CADA_MS: u64 = 1_000;

/// El WebSocket de la conexión en curso y si ya hubo saludo completo.
struct Socket {
    id: IdNodo,
    ws: WebSocket<Conexion>,
    saludado: bool,
}

/// Temporizadores que pide la reconexión, en ms monotónicos.
#[derive(Default)]
struct Temporizadores {
    reintento: Option<u64>,
    estabilidad: Option<u64>,
}

/// El estado del hilo.
struct Hilo {
    cfg: ConfigDelEnlace,
    url: Url,
    cola: Receiver<OrdenAlEnlace>,
    compartido: Arc<Compartido>,
    anfitrion: Box<dyn AnfitrionDelEnlace>,
    tiempo: Tiempo,
    reconexion: Reconexion,
    azar_de_reconexion: AzarDelSistema,
    credencial: CredencialDelNodo,
    verificador: VerificadorDePares,
    azar: AzarCriptografico,
    nucleo: NucleoNodo,
    socket: Option<Socket>,
    ultimo_nodo: u64,
    temporizadores: Temporizadores,
    preguntas: HashMap<IdDeRespuesta, SyncSender<ResultadoDelAsker>>,
    avales: HashMap<IdDeRespuesta, SyncSender<ResultadoDelAval>>,
    ultima_respuesta: u64,
    /// Instante de la última comprobación de la renovación proactiva.
    ultima_renovacion_ms: u64,
    /// Instante del último intento de volcar el tráfico.
    ultimo_volcado_ms: u64,
    /// El último volcado del tráfico falló: la racha ya tiene su línea en el registro.
    trafico_sin_apuntar: bool,
    /// Un envío falló o el núcleo pidió cerrar: se atiende al acabar el paso en curso (cerrar a
    /// mitad de una tanda de salidas dejaría la tanda a medias contra otro socket).
    cierre_pendiente: Option<CierrePendiente>,
    contadores: ContadoresDelEnlace,
    cambios: bool,
    ultima_publicacion_ms: u64,
}

/// Por qué hay que soltar el socket al terminar el paso.
enum CierrePendiente {
    /// El núcleo lo pidió: se cierra con cortesía (1000 y el motivo).
    Pedido(MotivoDeCierreLocal),
    /// El socket ya no sirve (envío fallido): se suelta sin más.
    Roto(String),
}

/// El cuerpo del hilo: arranca la reconexión y da vueltas hasta que se le pare.
pub(super) fn correr(
    cfg: ConfigDelEnlace,
    url: Url,
    piezas: PiezasDelEnlace,
    cola: Receiver<OrdenAlEnlace>,
    compartido: Arc<Compartido>,
) {
    let mut hilo = match Hilo::nuevo(cfg, url, piezas, cola, compartido) {
        Ok(h) => h,
        Err((mut anfitrion, motivo)) => {
            anfitrion.registrar(&linea_de_registro(
                "enlace_sin_identidad",
                vec![("error", Valor::Texto(motivo))],
            ));
            return;
        }
    };
    hilo.vivir();
}

impl Hilo {
    fn nuevo(
        cfg: ConfigDelEnlace,
        url: Url,
        piezas: PiezasDelEnlace,
        cola: Receiver<OrdenAlEnlace>,
        compartido: Arc<Compartido>,
    ) -> Result<Hilo, (Box<dyn AnfitrionDelEnlace>, String)> {
        let PiezasDelEnlace {
            identidad,
            renovador,
            origen_jwks,
            mut anfitrion,
            reloj,
        } = piezas;
        // Un JWKS guardado que no se puede leer no impide arrancar: el verificador irá a por uno
        // fresco al primer carnet de par (con su enfriamiento), y queda dicho en el registro.
        let jwks = match identidad.panel_jwks().map(Jwks::desde_valor) {
            None => None,
            Some(Ok(j)) => Some(j),
            Some(Err(e)) => {
                anfitrion.registrar(&linea_de_registro(
                    "jwks_guardado_ilegible",
                    vec![("error", Valor::Texto(e.to_string()))],
                ));
                None
            }
        };
        let origen = origen_jwks.map(|o| -> Box<dyn OrigenDeJwks> { o });
        let credencial = match CredencialDelNodo::nueva(identidad, renovador) {
            Ok(c) => c,
            Err(motivo) => return Err((anfitrion, motivo)),
        };
        let nucleo = NucleoNodo::nuevo(cfg.nodo.clone());
        let reconexion = Reconexion::nueva(cfg.reconexion);
        Ok(Hilo {
            url,
            cola,
            compartido,
            anfitrion,
            tiempo: Tiempo::nuevo(reloj),
            reconexion,
            azar_de_reconexion: AzarDelSistema::default(),
            credencial,
            verificador: VerificadorDePares::nuevo(jwks, origen),
            azar: AzarCriptografico,
            nucleo,
            socket: None,
            ultimo_nodo: 0,
            temporizadores: Temporizadores::default(),
            preguntas: HashMap::new(),
            avales: HashMap::new(),
            ultima_respuesta: 0,
            ultima_renovacion_ms: 0,
            ultimo_volcado_ms: 0,
            trafico_sin_apuntar: false,
            cierre_pendiente: None,
            contadores: ContadoresDelEnlace::default(),
            cambios: true,
            ultima_publicacion_ms: 0,
            cfg,
        })
    }

    /// La vida del hilo. Cota: dura lo que dura el enlace; cada vuelta duerme como mucho `tick`
    /// con socket (o hasta el siguiente temporizador sin él) y la bandera de parar se mira en cada
    /// una, así que una parada se atiende en una vuelta.
    fn vivir(&mut self) {
        self.suceso_de_reconexion(Suceso::Arrancar {
            activada: true,
            hay_identidad: true,
        });
        loop {
            if self.compartido.parar.load(Ordering::Acquire) {
                break;
            }
            let primera = self.esperar();
            if !self.atender_ordenes(primera) {
                break;
            }
            self.vencimientos();
            self.publicar(false);
        }
        self.apagar();
        self.publicar(true);
    }

    // -----------------------------------------------------------------------------------------
    // Esperar
    // -----------------------------------------------------------------------------------------

    /// El próximo instante (ms monotónicos) en que hay algo que hacer sin que llegue nada.
    fn proximo_instante(&self, ahora: u64, maximo: Duration) -> u64 {
        let nucleo = self
            .socket
            .as_ref()
            .and_then(|_| self.nucleo.proximo_vencimiento());
        [
            Some(ahora.saturating_add(milisegundos(maximo))),
            nucleo,
            self.temporizadores.reintento,
            self.temporizadores.estabilidad,
        ]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(ahora)
    }

    /// Duerme hasta lo primero que ocurra. Con socket: una trama o el límite (máximo `tick`). Sin
    /// socket: una orden o el siguiente temporizador. Devuelve la orden que despertó al hilo.
    fn esperar(&mut self) -> Option<OrdenAlEnlace> {
        let ahora = self.tiempo.monotono_ms();
        if self.socket.is_some() {
            let limite = self
                .tiempo
                .instante(self.proximo_instante(ahora, self.cfg.tick));
            let lectura = self.socket.as_mut()?.ws.leer(limite);
            self.lectura(lectura);
            return None;
        }
        let hasta = self.proximo_instante(ahora, ESPERA_SIN_SOCKET);
        match self
            .cola
            .recv_timeout(Duration::from_millis(hasta.saturating_sub(ahora)))
        {
            Ok(orden) => Some(orden),
            Err(RecvTimeoutError::Timeout) => None,
            // Quien aloja soltó la puerta sin parar: no queda nadie a quien servir.
            Err(RecvTimeoutError::Disconnected) => Some(OrdenAlEnlace::Parar),
        }
    }

    /// Lo que devolvió el socket.
    fn lectura(&mut self, lectura: Result<Lectura, crate::red::websocket::ErrorWebSocket>) {
        match lectura {
            Ok(Lectura::Texto(texto)) => self.del_broker(&texto),
            Ok(Lectura::Ping(_)) => self.entrada(Entrada::Latido),
            Ok(Lectura::Binario(_)) => {
                self.contadores.mensajes_binarios =
                    self.contadores.mensajes_binarios.saturating_add(1);
            }
            Ok(Lectura::Pong(_) | Lectura::PlazoVencido) => {}
            Ok(Lectura::Cerrado(cierre)) => {
                let codigo = cierre.codigo.map_or(0, CodigoCierre::valor);
                self.socket_caido(format!(
                    "el bróker cerró la conexión ({codigo} {})",
                    cierre.motivo
                ));
            }
            Err(e) => self.socket_caido(e.to_string()),
        }
    }

    /// Un mensaje de texto del bróker. Uno ilegible se cuenta y se registra sin su contenido.
    fn del_broker(&mut self, texto: &str) {
        match leer_sobre(texto) {
            Ok(sobre) => self.entrada(Entrada::DelBroker {
                sobre,
                bytes: texto.len(),
            }),
            Err(_) => {
                self.contadores.mensajes_ilegibles =
                    self.contadores.mensajes_ilegibles.saturating_add(1);
                self.registrar(&linea_de_registro(
                    "mensaje_ilegible",
                    vec![("bytes", Valor::Numero(texto.len() as f64))],
                ));
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // Órdenes locales
    // -----------------------------------------------------------------------------------------

    /// Atiende la orden que despertó al hilo y las que esperan, hasta [`ORDENES_POR_VUELTA`].
    /// `false` si hay que parar.
    fn atender_ordenes(&mut self, primera: Option<OrdenAlEnlace>) -> bool {
        let mut atendidas = 0;
        let mut siguiente = primera;
        loop {
            let orden = match siguiente.take() {
                Some(o) => o,
                None if atendidas >= ORDENES_POR_VUELTA => return true,
                None => match self.cola.try_recv() {
                    Ok(o) => o,
                    Err(TryRecvError::Empty) => return true,
                    Err(TryRecvError::Disconnected) => return false,
                },
            };
            atendidas += 1;
            self.cambios = true;
            match orden {
                OrdenAlEnlace::Parar => return false,
                OrdenAlEnlace::Preguntar {
                    peticion,
                    respuesta,
                } => {
                    let id = self.nueva_respuesta();
                    self.preguntas.insert(id, respuesta);
                    self.entrada(Entrada::Preguntar(Consulta {
                        respuesta: id,
                        vector: peticion.vector,
                        presupuesto: peticion.presupuesto,
                        ventana: peticion.ventana,
                    }));
                }
                OrdenAlEnlace::Avalar {
                    ask_id,
                    owner,
                    respuesta,
                } => {
                    let id = self.nueva_respuesta();
                    self.avales.insert(id, respuesta);
                    self.entrada(Entrada::Avalar {
                        respuesta: id,
                        ask_id,
                        owner,
                    });
                }
            }
        }
    }

    fn nueva_respuesta(&mut self) -> IdDeRespuesta {
        self.ultima_respuesta = self.ultima_respuesta.wrapping_add(1);
        IdDeRespuesta(self.ultima_respuesta)
    }

    // -----------------------------------------------------------------------------------------
    // El núcleo
    // -----------------------------------------------------------------------------------------

    /// Da `primera` al núcleo y ejecuta lo que pida, con las entradas que eso encadene.
    fn entrada(&mut self, primera: Entrada) {
        self.cambios = true;
        let mut cola = VecDeque::from([primera]);
        let mut vueltas = 0;
        while let Some(entrada) = cola.pop_front() {
            vueltas += 1;
            if vueltas > MAX_ENTRADAS_ENCADENADAS {
                self.contadores.entradas_descartadas = self
                    .contadores
                    .entradas_descartadas
                    .saturating_add(cola.len() as u64 + 1);
                break;
            }
            let momento = self.tiempo.momento();
            let reloj = self.tiempo.cronometro();
            let salidas = {
                let mut ctx = ContextoDelNodo {
                    momento,
                    verificador: &mut self.verificador,
                    credencial: &mut self.credencial,
                    azar: &mut self.azar,
                };
                self.nucleo.entrada(entrada, &mut ctx)
            };
            self.contadores.paso_mas_lento_us =
                self.contadores.paso_mas_lento_us.max(reloj.micros());
            self.volcar_lineas_de_credencial();
            for salida in salidas {
                self.salida(salida, &mut cola);
            }
        }
        if let Some(cierre) = self.cierre_pendiente.take() {
            match cierre {
                CierrePendiente::Pedido(motivo) => self.cerrar_por_el_nucleo(motivo),
                CierrePendiente::Roto(motivo) => self.socket_caido(motivo),
            }
        }
    }

    /// Ejecuta una salida del núcleo. Las que traen respuesta del almacén encolan su entrada.
    fn salida(&mut self, salida: Salida, cola: &mut VecDeque<Entrada>) {
        match salida {
            Salida::Enviar(texto) => self.enviar(&texto),
            Salida::Registrar(linea) => self.registrar(&linea),
            Salida::Emparejar { ask_id, vector } => {
                let reloj = self.tiempo.cronometro();
                let resultado = self.anfitrion.emparejar(&vector);
                self.contadores.emparejado_mas_lento_us =
                    self.contadores.emparejado_mas_lento_us.max(reloj.micros());
                cola.push_back(Entrada::Emparejado { ask_id, resultado });
            }
            Salida::RegistrarEntregas(orden) => {
                if let Err(error) = self.anfitrion.registrar_entregas(&orden) {
                    self.contadores.registros_fallidos =
                        self.contadores.registros_fallidos.saturating_add(1);
                    self.registrar(&linea_de_registro(
                        "serves_record_failed",
                        vec![
                            ("ask_id", Valor::Texto(orden.ask_id.clone())),
                            ("error", Valor::Texto(error)),
                        ],
                    ));
                }
            }
            Salida::ForzarCarnet => {
                let momento = self.tiempo.momento();
                // Un fallo ya lo registra `CarnetVigente`; la siguiente firma lo volverá a pedir.
                let _ = self.credencial.vigente(VidaExigida::Forzar, momento);
                self.volcar_lineas_de_credencial();
            }
            Salida::CerrarConexion(motivo) => {
                if self.cierre_pendiente.is_none() {
                    self.cierre_pendiente = Some(CierrePendiente::Pedido(motivo));
                }
            }
            Salida::Responder {
                respuesta,
                resultado,
            } => {
                if let Some(tx) = self.preguntas.remove(&respuesta) {
                    self.publicar_antes_de_responder();
                    // Capacidad 1 y un solo envío: nunca está llena. Si quien preguntó ya se fue,
                    // la respuesta no tiene destino y no es un fallo.
                    let _ = tx.try_send(resultado);
                }
            }
            Salida::ResponderAval {
                respuesta,
                resultado,
            } => {
                if let Some(tx) = self.avales.remove(&respuesta) {
                    self.publicar_antes_de_responder();
                    let _ = tx.try_send(resultado);
                }
            }
            Salida::Suceso(suceso) => self.suceso_del_nodo(suceso),
        }
    }

    /// Manda `texto` por el socket ACTUAL. Sin socket se cuenta; un fallo lo deja roto.
    fn enviar(&mut self, texto: &str) {
        let resultado = match self.socket.as_mut() {
            Some(s) if s.ws.esta_abierto() => s.ws.enviar_texto(texto),
            Some(_) | None => {
                self.contadores.envios_sin_socket =
                    self.contadores.envios_sin_socket.saturating_add(1);
                return;
            }
        };
        if let Err(e) = resultado {
            self.contadores.envios_fallidos = self.contadores.envios_fallidos.saturating_add(1);
            if self.cierre_pendiente.is_none() {
                self.cierre_pendiente = Some(CierrePendiente::Roto(e.to_string()));
            }
        }
    }

    fn suceso_del_nodo(&mut self, suceso: SucesoDelNodo) {
        match suceso {
            SucesoDelNodo::Saludado { peer_id, owner, .. } => {
                if let Some(s) = self.socket.as_mut() {
                    s.saludado = true;
                }
                self.suceso_de_reconexion(Suceso::ConexionEstablecida(DatosDeConexion {
                    peer_id: Some(peer_id),
                    owner: Some(owner),
                    cripto_de_peers: Some(true),
                    federados: None,
                }));
            }
            SucesoDelNodo::Reautenticado => {
                self.contadores.reautenticaciones =
                    self.contadores.reautenticaciones.saturating_add(1);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // El socket
    // -----------------------------------------------------------------------------------------

    /// El socket se cayó (o se rompió): el núcleo abandona lo que vivía y la reconexión decide.
    /// Antes del saludo es un intento fallido; después, un cierre del nodo conectado.
    fn socket_caido(&mut self, motivo: String) {
        let Some(socket) = self.socket.take() else {
            return;
        };
        drop(socket.ws);
        self.entrada(Entrada::Desconectado);
        let suceso = if socket.saludado {
            Suceso::NodoCerrado(socket.id)
        } else {
            Suceso::ConexionFallida(motivo)
        };
        self.suceso_de_reconexion(suceso);
    }

    /// Instante límite de un cierre cortés: ahora más `plazo_de_cierre`.
    ///
    /// Único sitio del cálculo: los dos cierres (pedido por el núcleo y ordenado por la
    /// reconexión) deben esperar al bróker lo mismo; con dos copias, tocar el plazo en una dejaba
    /// la otra esperando de más o de menos.
    fn limite_de_cierre(&self) -> Instant {
        self.tiempo.instante(
            self.tiempo
                .monotono_ms()
                .saturating_add(milisegundos(self.cfg.plazo_de_cierre)),
        )
    }

    /// El núcleo pidió cerrar (sin reto, sin `welcome`, silencio): cierre cortés y, para la
    /// reconexión, lo mismo que una caída.
    fn cerrar_por_el_nucleo(&mut self, motivo: MotivoDeCierreLocal) {
        let texto = motivo.como_texto().to_owned();
        // Antes del préstamo mutable del socket: el cálculo lee `self`.
        let limite = self.limite_de_cierre();
        if let Some(s) = self.socket.as_mut() {
            // El socket se da por perdido en cualquier caso (`socket_caido` lo suelta y reconecta):
            // un cierre cortés que falla no cambia el desenlace, pero se cuenta porque una racha
            // de ellos delata un transporte roto.
            if s.ws.cerrar(CodigoCierre::NORMAL, &texto, limite).is_err() {
                self.contadores.envios_fallidos = self.contadores.envios_fallidos.saturating_add(1);
            }
        }
        self.socket_caido(texto);
    }

    /// Cierre ordenado del socket `id` (lo pide la reconexión: parada o nodo descartado).
    fn cerrar_socket(&mut self, id: IdNodo) {
        if self.socket.as_ref().map(|s| s.id) != Some(id) {
            return;
        }
        let limite = self.limite_de_cierre();
        if let Some(mut s) = self.socket.take() {
            // El socket ya se sacó de `self.socket`: se suelta al terminar el bloque aunque el
            // cierre cortés falle. Se cuenta, no se propaga: no hay nada que reintentar.
            if s.ws.cerrar(CodigoCierre::SALIENDO, "", limite).is_err() {
                self.contadores.envios_fallidos = self.contadores.envios_fallidos.saturating_add(1);
            }
        }
        self.entrada(Entrada::Desconectado);
    }

    // -----------------------------------------------------------------------------------------
    // La reconexión
    // -----------------------------------------------------------------------------------------

    /// Da un suceso a la reconexión y ejecuta sus órdenes; las que contestan con otro suceso lo
    /// encadenan.
    fn suceso_de_reconexion(&mut self, primero: Suceso) {
        self.cambios = true;
        let mut sucesos = VecDeque::from([primero]);
        let mut vueltas = 0;
        while let Some(suceso) = sucesos.pop_front() {
            vueltas += 1;
            if vueltas > MAX_SUCESOS_ENCADENADOS {
                self.contadores.entradas_descartadas =
                    self.contadores.entradas_descartadas.saturating_add(1);
                break;
            }
            let ordenes = self
                .reconexion
                .manejar(suceso, &mut self.azar_de_reconexion);
            for orden in ordenes {
                if let Some(respuesta) = self.orden(orden) {
                    sucesos.push_back(respuesta);
                }
            }
        }
    }

    /// Ejecuta una orden de la reconexión; `Some` con la respuesta si la orden la tiene.
    fn orden(&mut self, orden: Orden) -> Option<Suceso> {
        let ahora = self.tiempo.monotono_ms();
        match orden {
            Orden::Registrar(texto) => {
                self.registrar(&texto);
                None
            }
            Orden::ResolverConexion => Some(self.resolver()),
            Orden::CrearNodo => Some(self.crear_nodo()),
            Orden::Conectar => {
                self.entrada(Entrada::Conectado);
                None
            }
            Orden::CerrarNodo(id) => {
                self.cerrar_socket(id);
                None
            }
            Orden::ProgramarReintento(plazo) => {
                self.temporizadores.reintento = Some(ahora.saturating_add(milisegundos(plazo)));
                None
            }
            Orden::CancelarReintento => {
                self.temporizadores.reintento = None;
                None
            }
            Orden::ProgramarEstabilidad(plazo) => {
                self.temporizadores.estabilidad = Some(ahora.saturating_add(milisegundos(plazo)));
                None
            }
            Orden::CancelarEstabilidad => {
                self.temporizadores.estabilidad = None;
                None
            }
        }
    }

    /// URL (ya validada al arrancar) y carnet con vida para el `hello` (renovado si toca).
    fn resolver(&mut self) -> Suceso {
        let momento = self.tiempo.momento();
        let carnet = self
            .credencial
            .vigente(VidaExigida::AlMenos(VIDA_MINIMA_DE_FIRMA), momento);
        self.volcar_lineas_de_credencial();
        match carnet {
            Ok(_) => Suceso::ConexionResuelta {
                url_del_broker: self.url.to_string(),
            },
            Err(e) => Suceso::ResolucionFallida(match e.causa {
                CausaDeFallo::Revocada => FalloDeResolucion::Revocada,
                CausaDeFallo::Otra => FalloDeResolucion::Otro(e.mensaje),
            }),
        }
    }

    /// Abre un WebSocket NUEVO; el anterior, si quedara alguno, se suelta antes: nada vuelve a
    /// escribir por un socket de otra conexión.
    fn crear_nodo(&mut self) -> Suceso {
        if let Some(viejo) = self.socket.take() {
            drop(viejo.ws);
            self.entrada(Entrada::Desconectado);
        }
        self.contadores.intentos_de_conexion =
            self.contadores.intentos_de_conexion.saturating_add(1);
        match WebSocket::conectar(&self.url, &self.cfg.websocket) {
            Ok(ws) => {
                self.ultimo_nodo = self.ultimo_nodo.wrapping_add(1);
                let id = IdNodo(self.ultimo_nodo);
                self.socket = Some(Socket {
                    id,
                    ws,
                    saludado: false,
                });
                Suceso::NodoCreado(id)
            }
            Err(e) => Suceso::CreacionFallida(e.to_string()),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Tiempo
    // -----------------------------------------------------------------------------------------

    /// Temporizadores de la reconexión, plazos del núcleo y renovación proactiva del carnet.
    fn vencimientos(&mut self) {
        let ahora = self.tiempo.monotono_ms();
        if self.temporizadores.reintento.is_some_and(|t| ahora >= t) {
            self.temporizadores.reintento = None;
            self.suceso_de_reconexion(Suceso::ReintentoVencido);
        }
        if self.temporizadores.estabilidad.is_some_and(|t| ahora >= t) {
            self.temporizadores.estabilidad = None;
            self.suceso_de_reconexion(Suceso::EstabilidadVencida);
        }
        if self.socket.is_some()
            && self
                .nucleo
                .proximo_vencimiento()
                .is_some_and(|t| ahora >= t)
        {
            self.entrada(Entrada::Vencimientos);
        }
        self.renovacion_proactiva(ahora);
        if ahora.saturating_sub(self.ultimo_volcado_ms)
            >= milisegundos(self.cfg.intervalo_de_trafico)
        {
            self.ultimo_volcado_ms = ahora;
            self.volcar_trafico();
        }
    }

    /// Lleva al almacén lo que el núcleo tiene contado. Si falla, vuelve entero al núcleo: ni se
    /// pierde ni se suma dos veces.
    fn volcar_trafico(&mut self) {
        let apuntes = self.nucleo.tomar_trafico();
        if apuntes.is_empty() {
            return;
        }
        match self.anfitrion.apuntar_trafico(&apuntes) {
            Ok(()) => self.trafico_sin_apuntar = false,
            Err(error) => {
                self.nucleo.devolver_trafico(apuntes);
                self.cambios = true;
                self.contadores.volcados_de_trafico_fallidos = self
                    .contadores
                    .volcados_de_trafico_fallidos
                    .saturating_add(1);
                // Una línea por racha: un almacén roto no llena el registro cada intervalo.
                if !std::mem::replace(&mut self.trafico_sin_apuntar, true) {
                    self.registrar(&linea_de_registro(
                        "trafico_sin_apuntar",
                        vec![("error", Valor::Texto(error))],
                    ));
                }
            }
        }
    }

    /// Con saludo y SIN sesiones ni preguntas en vuelo, pide el carnet con
    /// [`RENOVACION_PROACTIVA`] de vida: así la renovación (HTTP, hasta 5 s) no cae en mitad de una
    /// pregunta. Cuándo renovar lo decide `CarnetVigente`; aquí solo se elige el momento de
    /// preguntárselo.
    fn renovacion_proactiva(&mut self, ahora: u64) {
        let saludado = self.socket.as_ref().is_some_and(|s| s.saludado);
        let toca = ahora.saturating_sub(self.ultima_renovacion_ms)
            >= milisegundos(self.cfg.intervalo_de_renovacion);
        if !saludado || !toca {
            return;
        }
        self.ultima_renovacion_ms = ahora;
        let i = self.nucleo.instantanea();
        if i.sesiones_iniciadoras + i.sesiones_respondedoras + i.preguntas > 0 {
            return;
        }
        let momento = self.tiempo.momento();
        // El resultado no se usa: un fallo ya lo deja registrado `CarnetVigente` (se vuelca justo
        // debajo) y la siguiente firma volverá a pedir el carnet; renovar antes de tiempo es solo
        // una comodidad.
        let _ = self
            .credencial
            .vigente(VidaExigida::AlMenos(RENOVACION_PROACTIVA), momento);
        self.volcar_lineas_de_credencial();
    }

    // -----------------------------------------------------------------------------------------
    // Registro, estado y apagado
    // -----------------------------------------------------------------------------------------

    fn registrar(&mut self, linea: &str) {
        self.anfitrion.registrar(linea);
    }

    fn volcar_lineas_de_credencial(&mut self) {
        for linea in self.credencial.tomar_lineas() {
            self.anfitrion.registrar(&linea);
        }
        self.contadores.lineas_perdidas = self.credencial.lineas_perdidas();
    }

    /// Publica la instantánea si algo cambió (o cada segundo, para lo continuo). El cerrojo se
    /// toma solo para copiar: la instantánea se compone antes, fuera de él.
    fn publicar(&mut self, terminado: bool) {
        let ahora = self.tiempo.monotono_ms();
        if !terminado
            && !self.cambios
            && ahora.saturating_sub(self.ultima_publicacion_ms) < PUBLICAR_CADA_MS
        {
            return;
        }
        self.cambios = false;
        self.ultima_publicacion_ms = ahora;
        let momento = self.tiempo.momento();
        let supervisor = self.reconexion.estado();
        let carnet = Some(self.credencial.estado(momento));
        let nodo = Some(self.nucleo.instantanea());
        let contadores = self.contadores;
        let mut e = bloquear(&self.compartido.estado);
        e.supervisor = supervisor;
        e.carnet = carnet;
        e.nodo = nodo;
        e.contadores = contadores;
        e.terminado = terminado;
    }

    /// Publica el estado ANTES de entregar una respuesta: quien recibe la respuesta y mira
    /// `admin.status` ve ya los contadores de lo que la produjo.
    ///
    /// Causa raíz (e2e de la Colmena, intermitente): el estado se publicaba al final de la vuelta y
    /// la respuesta salía en mitad de ella, así que quien leía el estado nada más recibirla podía
    /// ver una instantánea de la vuelta anterior (una sesión abortada sin contar). El coste es una
    /// copia breve por respuesta, en la capa fría.
    fn publicar_antes_de_responder(&mut self) {
        self.cambios = true;
        self.publicar(false);
    }

    /// Parada ordenada: la reconexión se detiene (cancela temporizadores y cierra el socket con
    /// 1001); lo que aún esperaba respuesta se suelta (quien espera recibe `SinEnlace`).
    fn apagar(&mut self) {
        self.suceso_de_reconexion(Suceso::Detener);
        if let Some(id) = self.socket.as_ref().map(|s| s.id) {
            self.cerrar_socket(id);
        }
        // Después de cerrar: lo que se corta al apagar también se cuenta.
        self.volcar_trafico();
        self.preguntas.clear();
        self.avales.clear();
    }
}
