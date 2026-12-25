//! El núcleo PURO del nodo de la Colmena sobre el relé cifrado (5.1 a 5.4 de la especificación).
//!
//! Entran mensajes del bróker ya decodificados, órdenes locales («pregunta esto», «avala esto»),
//! lo que el enlace trae del almacén y el paso del tiempo; salen mensajes que enviar al bróker,
//! órdenes hacia el almacén y la conexión (como DATOS, no como llamadas) y sucesos. Sin sockets,
//! sin hilos, sin disco, sin HTTP y sin leer el reloj ni el azar: todo entra por
//! [`ContextoDelNodo`]. Quien lo aloja (el enlace, otra pieza) ejecuta las salidas en orden.
//!
//! El nodo es dueño de QUÉ sesiones y preguntas viven y de a quién va cada trama, y de nada más:
//! dentro de una sesión manda la sesión (`rele::sesion`); el formato es de `rele::trama`,
//! `rele::registro` y `protocolo`; «¿vale este carnet?» es de `pares`; los topes y plazos, de
//! `protocolo`; la reconexión, de `reconexion`. Troceo por cometido:
//!
//! - `conexion`: fase de la conexión, saludo con la prueba de posesión de 3.8, `reauth` y silencio.
//! - `preguntas`: lado del que pregunta (ventana de ofertas, entregas, reintentos y aval).
//! - `respondedor`: lado del que responde (`probe`, candidatos preparados, sesiones entrantes).
//! - `enrutado`: a qué sesión va cada trama y qué se hace con lo que una sesión devuelve.
//! - `tabla`: las sesiones vivas y sus topes. `tratos`: la memoria de avales.
//! - `cable`: la forma de los mensajes de control. `azar`: de dónde sale el azar.
//! - `contadores` y `diario`: lo que se cuenta y lo que se registra.
//! - `trafico`: el acumulado de tráfico que quien aloja vuelca al almacén.
//!
//! Fail-closed: nada se adopta ni se registra como servido hasta que la sesión lo autoriza. La
//! palabra del bróker (`offers`, `from`, `welcome`) solo sirve para enrutar, nunca como identidad.
//! La entrada hostil del bróker no entra jamás en pánico: lo ilegible se cuenta y se descarta.
//!
//! Puerta pública: [`NucleoNodo`], [`Entrada`], [`Salida`], [`SucesoDelNodo`], [`ContextoDelNodo`],
//! [`ConfigDelNodo`], [`Consulta`], [`IdDeRespuesta`], [`OrdenDeRegistro`], [`InstantaneaDelNodo`],
//! [`FuenteDeAzar`], [`AzarCriptografico`], [`Contadores`], [`Cuenta`], [`ResultadoDelAval`],
//! [`MotivoDeCierreLocal`] y [`FaseDeConexion`].

#![warn(clippy::wildcard_enum_match_arm)]

mod azar;
mod cable;
mod conexion;
mod contadores;
mod diario;
mod enrutado;
mod preguntas;
mod respondedor;
mod tabla;
mod trafico;
mod tratos;

#[cfg(test)]
mod pruebas;

use std::time::Duration;

pub use self::azar::{AzarCriptografico, FuenteDeAzar};
use self::conexion::Conexion;
pub use self::conexion::{FaseDeConexion, MotivoDeCierreLocal};
pub use self::contadores::{Contadores, Cuenta};
use self::diario::linea;
pub(crate) use self::diario::linea_de_registro;
use self::preguntas::Preguntas;
use self::respondedor::Preparados;
use self::tabla::TablaDeSesiones;
use self::trafico::TraficoPendiente;
pub use self::tratos::ResultadoDelAval;
use self::tratos::Tratos;
use crate::almacen::id::IdMemoria;
use crate::almacen::trafico::Apunte;
use crate::colmena::emparejar::SparkCompartido;
use crate::colmena::pares::VerificadorDePares;
use crate::colmena::protocolo::{Sobre, TipoMensaje};
use crate::colmena::rele::sesion::{ContextoDeSesion, CredencialPropia, Momento};
use crate::colmena::seccion::ResultadoDelAsker;
use crate::json::{objeto, Valor};

/// Con qué identifica el enlace una respuesta que espera (una pregunta o un aval): el núcleo la
/// devuelve tal cual en la salida que la resuelve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IdDeRespuesta(pub u64);

/// Lo que el nodo necesita saber de sí mismo al crearse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigDelNodo {
    /// Espacio de embeddings (`hello` y `ask`): solo se mezclan vectores del mismo espacio.
    pub embedder_id: String,
    /// Versión del motor, opcional en el `hello`.
    pub engram_version: Option<String>,
}

/// Lo que el enlace pone en cada entrada: el instante, el verificador de carnets de par (con su
/// JWKS y su refetch), la credencial propia y el azar.
pub struct ContextoDelNodo<'a> {
    /// El instante de la entrada, leído UNA vez.
    pub momento: Momento,
    /// Quien dice si un carnet de par vale ahora.
    pub verificador: &'a mut VerificadorDePares,
    /// La identidad propia.
    pub credencial: &'a mut dyn CredencialPropia,
    /// Bytes aleatorios (claves de sesión, secreto de la pregunta, identificadores).
    pub azar: &'a mut dyn FuenteDeAzar,
}

impl ContextoDelNodo<'_> {
    /// La parte que necesita una sesión.
    fn de_sesion(&mut self) -> ContextoDeSesion<'_> {
        ContextoDeSesion {
            momento: self.momento,
            verificador: &mut *self.verificador,
            credencial: &mut *self.credencial,
        }
    }
}

/// Qué le puede pasar al nodo.
#[derive(Debug)]
pub enum Entrada {
    /// El WebSocket se abrió: empieza la espera del `challenge`.
    Conectado,
    /// El WebSocket se cerró (o se pidió cerrarlo): se abandona todo lo que vivía.
    Desconectado,
    /// Un ping del bróker: señal de vida y arranque de la vigilancia del silencio.
    Latido,
    /// Un mensaje del bróker ya decodificado, con los bytes que midió el mensaje de WebSocket (el
    /// tope de las tramas `relay` se aplica a esa cifra).
    DelBroker {
        /// El sobre.
        sobre: Sobre,
        /// Bytes del mensaje recibido tal cual.
        bytes: usize,
    },
    /// Orden local: preguntar a la Colmena.
    Preguntar(Consulta),
    /// Orden local: avalar la entrega de `owner` en `ask_id`.
    Avalar {
        /// Con qué se devolverá el resultado.
        respuesta: IdDeRespuesta,
        /// La pregunta.
        ask_id: String,
        /// El dueño (verificado) que aportó los Sparks.
        owner: String,
    },
    /// El enlace terminó de emparejar contra el almacén (respuesta a `Salida::Emparejar`).
    Emparejado {
        /// La pregunta ajena.
        ask_id: String,
        /// Los candidatos, o el fallo del almacén en texto.
        resultado: Result<Vec<SparkCompartido>, String>,
    },
    /// Solo el paso del tiempo.
    Vencimientos,
}

/// Una pregunta que el enlace pide lanzar a la Colmena.
#[derive(Debug, Clone, PartialEq)]
pub struct Consulta {
    /// Con qué se devolverá el resultado.
    pub respuesta: IdDeRespuesta,
    /// El vector de la consulta.
    pub vector: Vec<f32>,
    /// Presupuesto total de la pregunta.
    pub presupuesto: Duration,
    /// Ventana de ofertas (se recorta al presupuesto).
    pub ventana: Duration,
}

/// Una orden de registrar entregas servidas en el almacén (`hive_serves`), como datos.
#[derive(Debug, Clone, PartialEq)]
pub struct OrdenDeRegistro {
    /// Ids locales de los Sparks servidos.
    pub spark_ids: Vec<IdMemoria>,
    /// La pregunta.
    pub ask_id: String,
    /// Dueño VERIFICADO del carnet de quien recibió.
    pub to_owner: String,
    /// `peer_id` de quien recibió, según el bróker.
    pub to_peer: String,
    /// Instante de pared de la entrega (ms).
    pub servido_en_ms: i64,
}

/// Sucesos de la vida de la conexión que el enlace debe conocer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SucesoDelNodo {
    /// El bróker aceptó el saludo (`welcome`). Datos según el bróker.
    Saludado {
        /// `peer_id` de esta conexión.
        peer_id: String,
        /// Dueño que el bróker asigna a este nodo.
        owner: String,
        /// Tenant que dice el bróker (solo cosmético: el propio es el del carnet).
        tenant: String,
    },
    /// El bróker aceptó la re-autenticación.
    Reautenticado,
}

/// Lo que el núcleo pide al enlace, en orden.
#[derive(Debug, PartialEq)]
pub enum Salida {
    /// Mandar este texto al bróker por el WebSocket.
    Enviar(String),
    /// Una línea de registro (JSON con `event`).
    Registrar(String),
    /// Consultar el almacén con este vector y devolver `Entrada::Emparejado`.
    Emparejar {
        /// La pregunta ajena.
        ask_id: String,
        /// El vector, ya como `f32`.
        vector: Vec<f32>,
    },
    /// Registrar en el almacén una entrega servida (best-effort: un fallo no tumba nada).
    RegistrarEntregas(OrdenDeRegistro),
    /// Renovar el carnet propio a la fuerza (`VidaExigida::Forzar`) antes de la siguiente entrada.
    ForzarCarnet,
    /// Cerrar el WebSocket por este motivo.
    CerrarConexion(MotivoDeCierreLocal),
    /// Resolver una pregunta propia.
    Responder {
        /// La que pidió el enlace.
        respuesta: IdDeRespuesta,
        /// Lo que llegó (`resultados: None` si no llegó a resolverse).
        resultado: ResultadoDelAsker,
    },
    /// Resolver un aval.
    ResponderAval {
        /// La que pidió el enlace.
        respuesta: IdDeRespuesta,
        /// Qué pasó.
        resultado: ResultadoDelAval,
    },
    /// Un suceso de la conexión.
    Suceso(SucesoDelNodo),
}

impl Salida {
    /// Manda `sobre`. El escritor solo falla por anidamiento excesivo, imposible con estos cuerpos
    /// planos; si ocurriera, el fallo sale como línea de registro y no se pierde en silencio.
    fn enviar(sobre: &Sobre) -> Salida {
        match sobre.codificar() {
            Ok(texto) => Salida::Enviar(texto),
            Err(e) => linea(
                "mensaje_no_codificable",
                vec![("error", Valor::Texto(e.to_string()))],
            ),
        }
    }
}

/// El estado del nodo como datos, para `admin.status` (bajo `hive.rele`).
#[derive(Debug, Clone)]
pub struct InstantaneaDelNodo {
    /// Fase de la conexión.
    pub fase: FaseDeConexion,
    /// `peer_id` de la conexión, si hay saludo.
    pub peer_id: Option<String>,
    /// Sesiones vivas que abrió este nodo.
    pub sesiones_iniciadoras: usize,
    /// Sesiones vivas que abrió otro nodo con este.
    pub sesiones_respondedoras: usize,
    /// Lotes de candidatos preparados (y por preparar).
    pub preparados: usize,
    /// Tratos de aval recordados.
    pub tratos: usize,
    /// Preguntas propias vivas.
    pub preguntas: usize,
    /// Los contadores.
    pub contadores: Contadores,
}

impl InstantaneaDelNodo {
    /// El estado como JSON.
    pub fn a_json(&self) -> Valor {
        let n = |x: usize| Valor::Numero(x as f64);
        objeto([
            ("fase", Valor::Texto(self.fase.como_texto().to_owned())),
            (
                "peer_id",
                self.peer_id.clone().map_or(Valor::Nulo, Valor::Texto),
            ),
            (
                "sesiones",
                objeto([
                    ("iniciadoras", n(self.sesiones_iniciadoras)),
                    ("respondedoras", n(self.sesiones_respondedoras)),
                ]),
            ),
            ("preparados", n(self.preparados)),
            ("tratos", n(self.tratos)),
            ("preguntas", n(self.preguntas)),
            ("contadores", self.contadores.a_json()),
        ])
    }
}

/// El núcleo del nodo.
pub struct NucleoNodo {
    cfg: ConfigDelNodo,
    conexion: Conexion,
    preguntas: Preguntas,
    preparados: Preparados,
    tratos: Tratos,
    sesiones: TablaDeSesiones,
    cuentas: Contadores,
    /// Lo contado del tráfico que aún no está en el almacén.
    trafico: TraficoPendiente,
    /// Instante (monotónico) de la última renovación forzada por rechazo de un par como
    /// respondedor: acota la auto-cura a una por minuto.
    ultima_renovacion_forzada_ms: Option<u64>,
}

impl NucleoNodo {
    /// Un nodo sin conexión.
    pub fn nuevo(cfg: ConfigDelNodo) -> NucleoNodo {
        NucleoNodo {
            cfg,
            conexion: Conexion::nueva(),
            preguntas: Preguntas::default(),
            preparados: Preparados::default(),
            tratos: Tratos::default(),
            sesiones: TablaDeSesiones::default(),
            cuentas: Contadores::default(),
            trafico: TraficoPendiente::nuevo(),
            ultima_renovacion_forzada_ms: None,
        }
    }

    /// Atiende una entrada y devuelve lo que hay que hacer, en orden.
    pub fn entrada(&mut self, entrada: Entrada, ctx: &mut ContextoDelNodo<'_>) -> Vec<Salida> {
        let mut fuera = Vec::new();
        let ahora = ctx.momento.monotono_ms;
        self.preparados.podar(ahora);
        self.tratos.podar(ahora);
        match entrada {
            Entrada::Conectado => self.conexion.al_conectar(ahora),
            Entrada::Desconectado => self.al_desconectar(ahora, &mut fuera),
            Entrada::Latido => self.conexion.latido(ahora),
            Entrada::DelBroker { sobre, bytes } => self.del_broker(sobre, bytes, ctx, &mut fuera),
            Entrada::Preguntar(consulta) => self.preguntar(consulta, ctx, &mut fuera),
            Entrada::Avalar {
                respuesta,
                ask_id,
                owner,
            } => self.avalar(respuesta, &ask_id, &owner, ctx, &mut fuera),
            Entrada::Emparejado { ask_id, resultado } => {
                self.emparejado(&ask_id, resultado, ctx, &mut fuera);
            }
            Entrada::Vencimientos => {
                self.conexion.vencimiento(ahora, &mut fuera);
                self.vencer_sesiones(ctx, &mut fuera);
            }
        }
        self.avanzar_preguntas(ctx, &mut fuera);
        fuera
    }

    /// Cuándo (reloj monotónico) hay que volver a llamar con [`Entrada::Vencimientos`]; `None` si
    /// no hay nada pendiente.
    pub fn proximo_vencimiento(&self) -> Option<u64> {
        [
            self.conexion.proximo_vencimiento(),
            self.sesiones.proximo_vencimiento(),
            self.preguntas.proximo_vencimiento(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// El estado actual, para `admin.status`.
    pub fn instantanea(&self) -> InstantaneaDelNodo {
        let (iniciadoras, respondedoras) = self.sesiones.por_rol();
        InstantaneaDelNodo {
            fase: self.conexion.fase(),
            peer_id: self.conexion.peer_id().map(str::to_owned),
            sesiones_iniciadoras: iniciadoras,
            sesiones_respondedoras: respondedoras,
            preparados: self.preparados.len(),
            tratos: self.tratos.len(),
            preguntas: self.preguntas.len(),
            contadores: self.cuentas.clone(),
        }
    }

    /// Los contadores.
    pub fn contadores(&self) -> &Contadores {
        &self.cuentas
    }

    /// Se lleva el tráfico contado desde el volcado anterior.
    pub fn tomar_trafico(&mut self) -> Vec<Apunte> {
        self.trafico.tomar()
    }

    /// Devuelve el tráfico que no se pudo volcar, para el siguiente intento.
    pub fn devolver_trafico(&mut self, apuntes: Vec<Apunte>) {
        self.trafico.devolver(apuntes, &mut self.cuentas);
    }

    /// La conexión se perdió: se abandona lo que vivía. Los tratos de aval se conservan (el aval
    /// del usuario llega minutos después y la ventana ya los acota).
    fn al_desconectar(&mut self, ahora_ms: u64, fuera: &mut Vec<Salida>) {
        self.abandonar_preguntas(ahora_ms, fuera);
        let perdidas = self.sesiones.vaciar().len();
        self.trafico.cortadas(perdidas as u64, &mut self.cuentas);
        if perdidas > 0 {
            fuera.push(linea(
                "sesiones_abandonadas",
                vec![("n", Valor::Numero(perdidas as f64))],
            ));
        }
        self.preparados.vaciar();
        self.conexion.al_desconectar();
    }

    /// Un mensaje del bróker. Todo mensaje, también uno que no se sepa leer, es señal de vida.
    fn del_broker(
        &mut self,
        sobre: Sobre,
        bytes: usize,
        ctx: &mut ContextoDelNodo<'_>,
        fuera: &mut Vec<Salida>,
    ) {
        self.conexion.senal(ctx.momento.monotono_ms);
        let de_conexion_abierta = match sobre.tipo {
            TipoMensaje::Probe
            | TipoMensaje::Offers
            | TipoMensaje::AskAck
            | TipoMensaje::NoOffer
            | TipoMensaje::Relay
            | TipoMensaje::RelayError => true,
            TipoMensaje::Hello
            | TipoMensaje::Welcome
            | TipoMensaje::Challenge
            | TipoMensaje::Reauth
            | TipoMensaje::Ask
            | TipoMensaje::Match
            | TipoMensaje::Usage
            | TipoMensaje::Error => false,
        };
        // Antes del saludo completo no se atiende nada de la audiencia: fail-closed.
        if de_conexion_abierta && !self.conexion.esta_conectada() {
            self.cuentas.sumar(Cuenta::MensajesDeConexionInvalidos);
            return;
        }
        match sobre.tipo {
            TipoMensaje::Challenge => {
                self.conexion
                    .reto(&sobre.payload, &self.cfg, ctx, fuera, &mut self.cuentas);
            }
            TipoMensaje::Welcome => self
                .conexion
                .welcome(&sobre.payload, fuera, &mut self.cuentas),
            TipoMensaje::Reauth => {
                self.conexion
                    .reauth(&sobre.payload, &self.cfg, ctx, fuera, &mut self.cuentas);
            }
            TipoMensaje::Error => {
                self.cuentas.sumar(Cuenta::ErroresDelBroker);
                let (code, message) = cable::leer_error(&sobre.payload);
                fuera.push(linea(
                    "broker_error",
                    vec![
                        ("code", Valor::Texto(code)),
                        ("message", Valor::Texto(message)),
                    ],
                ));
            }
            TipoMensaje::Probe => self.probe(&sobre.payload, ctx, fuera),
            TipoMensaje::Offers => self.oferta(&sobre.payload, ctx, fuera),
            TipoMensaje::AskAck => self.ask_ack(&sobre.payload),
            TipoMensaje::NoOffer => self.no_offer(&sobre.payload),
            TipoMensaje::Relay => self.relay(&sobre, bytes, ctx, fuera),
            TipoMensaje::RelayError => self.relay_error(&sobre, ctx, fuera),
            // Tipos que el nodo manda al bróker y jamás recibe de él.
            TipoMensaje::Hello | TipoMensaje::Ask | TipoMensaje::Match | TipoMensaje::Usage => {
                self.cuentas.sumar(Cuenta::TiposInesperados);
            }
        }
    }
}
