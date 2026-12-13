//! Contrato del protocolo de la colmena federada (porte de `src/hive-protocol.js`, espejo del
//! contrato canónico del bróker).
//!
//! Es el DUEÑO de lo que nodo y bróker comparten: los tipos de mensaje (un `enum` cerrado, con un
//! único sitio donde viven sus nombres de cable), el sobre común, las constantes de plazo del
//! contrato, los códigos de cierre y de rechazo y la regla de «mismo espacio de embeddings». Quien
//! necesite uno de esos nombres o plazos se lo pide a este módulo: ninguna otra pieza los escribe.
//!
//! Los errores de este módulo viven aquí y no en `error.rs` a propósito: la rama de la colmena se
//! funde con otras que editan ese fichero, y el cometido (el sobre del protocolo) es propio.
//!
//! Invariantes del diseño: el bróker NUNCA ve el contenido de un Spark; por la señalización viaja
//! el VECTOR de la pregunta, no el texto; los `match` son cero-contenido; los Sparks viajan cifrados
//! de extremo a extremo A TRAVÉS del bróker (relé, contrato 0.6.0), que solo ve tramas opacas.
//!
//! Este módulo es también el ÚNICO dueño de los nombres de campo ([`campos`]) y de los topes del
//! cable del relé: quien codifica o decodifica una trama (`rele::trama`) y quien la valida se los
//! pide aquí y no escribe ninguno por su cuenta.
//!
//! Puerta pública: [`TipoMensaje`], [`Sobre`], [`construir_sobre`], [`leer_sobre`],
//! [`leer_sobre_de_bytes`], [`mismo_espacio_de_embeddings`], [`CodigoDeCierre`],
//! [`CodigoDeRechazo`], [`ErrorProtocolo`], [`campos`] y las constantes del contrato.

use std::fmt;
use std::time::Duration;

use crate::cifra::MAX_MENSAJE_NOISE;
use crate::compat_js::a_cadena_js;
use crate::error::ErrorJson;
use crate::json::{escribir, leer, Objeto, Valor};

/// Versión del protocolo (`PROTOCOL_VERSION`). Cambiarla rompe la compatibilidad bróker-nodo; las
/// ampliaciones de 0.2.0 a 0.6.0 fueron todas ADITIVAS (un extremo viejo descarta lo que no
/// conoce), por eso la versión recibida NO se compara jamás: no hay corte por versión. La 0.6.0
/// añade el relé cifrado y la prueba de posesión; la compatibilidad real se negocia por
/// [`CAPACIDAD_RELE`] en el `hello`.
pub const VERSION_DEL_PROTOCOLO: &str = "0.6.0";

/// Tolerancia de reloj al juzgar si un carnet SIGUE vigente (`TOLERANCIA_RELOJ_SECS`). Vive en el
/// contrato y no en cada extremo porque el bróker y los nodos tienen que coincidir en CUÁNDO deja
/// de valer un carnet: uno más estricto cerraría sesiones que todos los peers consideran válidas.
pub const TOLERANCIA_DE_RELOJ: Duration = Duration::from_secs(60);

/// Plazo que el bróker da a un nodo para presentar su `hello` fresco tras un `reauth`, antes de
/// cerrar la sesión (`MARGEN_REAUTH_MS`). Viaja también en el propio `reauth` (`plazo_ms`).
pub const MARGEN_DE_REAUTENTICACION: Duration = Duration::from_millis(30_000);

/// Periodo del latido (ping WebSocket) del bróker (`LATIDO_MS`). El nodo lo usa al revés: si un
/// bróker que YA latía se queda mudo [`CICLOS_DE_SILENCIO`] ciclos, reconecta.
pub const LATIDO: Duration = Duration::from_millis(30_000);

/// Ciclos de latido mudo que el nodo tolera antes de dar la conexión por muerta
/// (`CICLOS_SILENCIO`). Solo se vigila tras recibir el primer ping: un bróker que nunca latió no
/// debe provocar reconexiones en bucle.
pub const CICLOS_DE_SILENCIO: u32 = 3;

/// Vida de una pregunta en el bróker (`ASK_TTL_MS`) y de un lote de candidatos preparados en el
/// nodo (`PREPARED_TTL_MS`). Un solo dueño para los dos: el segundo es un espejo del primero y si
/// uno cambia el otro tiene que cambiar.
pub const TTL_DE_PREGUNTA: Duration = Duration::from_millis(60_000);

/// Cuánto se recuerda una entrega por si el usuario avala (`VENTANA_AVAL_MS`). Pasada la ventana
/// el aval devuelve `fuera_de_ventana`; también acota la memoria de tratos del nodo.
pub const VENTANA_DE_AVAL: Duration = Duration::from_millis(5 * 60_000);

/// Capacidad que un nodo declara en su `hello` (`capacidades`) para hablar el relé cifrado. Quien
/// no la declara es un nodo 4.x que solo entiende WebRTC y el bróker lo trata aparte.
pub const CAPACIDAD_RELE: &str = "relay/1";

/// Cuánto espera un nodo el `challenge` del bróker tras abrir el WebSocket antes de dar el bróker
/// por anterior al contrato 0.6.0 (`PLAZO_RETO_NODO`). Sin reto no hay prueba de posesión posible
/// y el nodo no manda `hello`.
pub const PLAZO_RETO_NODO: Duration = Duration::from_secs(5);

/// Bytes del reto (`nonce`) del `challenge` y del `reauth`: 256 bits de un solo uso.
pub const BYTES_DEL_RETO: usize = 32;

/// Bytes de la firma Ed25519 de la prueba de posesión del `hello`.
pub const BYTES_DE_LA_PRUEBA: usize = 64;

/// Caracteres base64url sin relleno del `ask_tag` (SHA-256 de 32 bytes).
pub const CARACTERES_DEL_ASK_TAG: usize = 43;

/// Bytes crudos de la `sesion` de una trama `relay`.
pub const BYTES_DE_SESION: usize = 16;

/// Caracteres base64url sin relleno de la `sesion` (16 bytes).
pub const CARACTERES_DE_SESION: usize = 22;

/// Tope del texto JSON de UNA trama `relay`, medido sobre el mensaje recibido tal cual (no sobre
/// su reserialización). Lo aplican igual el bróker y el nodo: si difirieran, una trama válida para
/// uno moriría en el otro.
pub const TOPE_TRAMA_RELE: usize = 98_304;

/// Tope de UN mensaje (y de una trama) WebSocket del enlace de la Colmena: la trama `relay` más
/// margen para los mensajes del bróker que no son `relay` (`welcome`, `offers`, `error`).
/// Único dueño: sin él regía el 1 MiB por defecto de la capa WebSocket, diez veces lo que el
/// contrato admite en una trama, y un bróker hostil podía hacer reservar ese tamaño por mensaje.
pub const TOPE_MENSAJE_DEL_ENLACE: usize = TOPE_TRAMA_RELE + 32 * 1024;

/// Mínimo de bytes de `datos` ya decodificados: una trama sin carga no es un mensaje Noise ni un
/// registro.
pub const MIN_DATOS_RELE: usize = 1;

/// Máximo de bytes de `datos` ya decodificados: el marco de Noise. El tope es el del núcleo Noise
/// y se re-exporta aquí para que el límite del cable y el del marco no puedan divergir.
pub const MAX_DATOS_RELE: usize = MAX_MENSAJE_NOISE;

/// Mínimo y máximo de bytes UTF-8 de un `ask_id`.
pub const MIN_ASK_ID: usize = 1;
/// Véase [`MIN_ASK_ID`].
pub const MAX_ASK_ID: usize = 128;

/// Máximo de bytes del identificador de par (`to`/`from`). No es un tope del contrato: el bróker
/// emite UUID de 36 bytes, y este límite solo acota lo que un bróker hostil pueda mandar.
pub const MAX_ID_DE_PAR: usize = 128;

/// Máximo de bytes del nombre de una suite en el cable. El prólogo lo codifica con un byte de
/// longitud, así que 255 es además el techo técnico.
pub const MAX_BYTES_DE_SUITE: usize = 255;

/// Máximo de suites que un iniciador ofrece en `suites` (y que entran en el prólogo).
pub const MAX_SUITES_OFRECIDAS: usize = 8;

/// Máximo de bytes del `message` opcional de un `aborto` o `relay_error`.
pub const MAX_BYTES_DE_MENSAJE: usize = 200;

/// Máximo de bytes en claro de una carga de apretón (carnet y firma): un carnet admite hasta
/// [`crate::cifra::LIMITE_JWT`] bytes.
pub const MAX_CARGA_APRETON: usize = 20_480;

/// Máximo de bytes en claro de UN registro de transporte (tipo y datos incluidos).
pub const MAX_REGISTRO: usize = 16_384;

/// Máximo de bytes del documento de entrega reensamblado (256 KiB).
pub const MAX_DOCUMENTO: usize = 262_144;

/// Máximo de Sparks que se aceptan en UNA entrega recibida. Un documento de 256 KiB admite miles de
/// `{}` mínimos, y retenerlos antes de recortar a los pocos que se enseñan es memoria y CPU que
/// regala un nodo hostil; lo que pasa de aquí se descarta al leer (la sección enseña 3).
pub const MAX_SPARKS_POR_ENTREGA: usize = 16;

/// Ventana deslizante del límite de `probe` atendidos (ver [`MAX_PROBES_POR_VENTANA`]).
pub const VENTANA_DE_PROBES: Duration = Duration::from_secs(10);

/// Máximo de `probe` que se emparejan contra el almacén dentro de [`VENTANA_DE_PROBES`]. Cada
/// uno cuesta un KNN síncrono en el hilo del enlace, que también lleva el latido: sin límite, un
/// nodo con carnet válido lo satura con preguntas que no emparejan. El que sobra se contesta
/// «no tengo» sin llamar al anfitrión y se cuenta.
pub const MAX_PROBES_POR_VENTANA: usize = 64;

/// Máximo de registros (y de tramas `relay`) por sentido y sesión. El bróker aplica el mismo
/// número a las tramas; una entrega máxima son 17.
pub const MAX_REGISTROS_POR_SENTIDO: usize = 64;

/// Máximo de bytes UTF-8 del motivo de un `CIERRE`: cabe en el límite de 123 bytes del `reason`
/// de un cierre WebSocket.
pub const MAX_BYTES_DE_MOTIVO: usize = 123;

/// Plazo del respondedor entre el mensaje 1 y el 3 del apretón del relé. Acota lo que cuesta a un
/// respondedor un iniciador que abre sesiones y no las termina.
pub const PLAZO_APRETON: Duration = Duration::from_secs(10);

/// Plazo del respondedor entre el último trozo de la entrega y el acuse: con o sin él, la sesión
/// termina.
pub const PLAZO_ACUSE: Duration = Duration::from_secs(10);

/// `d` en milisegundos, saturado (ningún plazo del contrato se acerca al tope de `u64`). Único
/// dueño de la conversión: los plazos de este módulo se miden en ms en los relojes monotónicos.
pub fn milisegundos(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// Máximo de pares distintos que se recuerdan como «ya contestaron» en una pregunta propia. La
/// audiencia real es menor; el tope solo impide que un bróker hostil haga crecer el conjunto.
pub const MAX_RESPONDIDOS_POR_PREGUNTA: usize = 4096;

/// Plazo del nodo entre su `hello` y el `welcome` del bróker. Pasado, la conexión se da por
/// fallida: un bróker que calla tras el `hello` no admite al nodo y esperar más solo lo cuelga.
pub const PLAZO_WELCOME: Duration = Duration::from_secs(10);

/// Máximo de sesiones del relé vivas a la vez en un nodo, en cualquiera de los dos roles. Acota la
/// memoria y el trabajo de apretones que un bróker hostil o un par pueden imponer.
pub const MAX_SESIONES_VIVAS: usize = 64;

/// Máximo de sesiones vivas con un mismo par. Un solo par no puede acaparar la tabla entera.
pub const MAX_SESIONES_POR_PAR: usize = 8;

/// Máximo de lotes de candidatos preparados (y por preparar) para preguntas ajenas. Superado, el
/// nodo contesta `tengo:false`.
pub const MAX_PREPARADOS: usize = 256;

/// Máximo de tratos de aval recordados. Superado, se expulsa el más antiguo (y se cuenta).
pub const MAX_TRATOS_DE_AVAL: usize = 256;

/// Máximo de preguntas propias vivas a la vez. No viene del contrato: acota el estado que puede
/// crear la cola de órdenes locales.
pub const MAX_PREGUNTAS_VIVAS: usize = 32;

/// Máximo de coordenadas del vector de una pregunta (propia o recibida en un `probe`). Es el tope
/// que el bróker aplica a un `ask` (`MAX_DIMENSIONES_ASK`).
pub const MAX_DIMENSIONES_ASK: usize = 4096;

/// Plazo mínimo que se concede a una oferta aunque el presupuesto de la pregunta se haya
/// agotado casi del todo (`Math.max(50, ...)` de `askVector`).
pub const PLAZO_MINIMO_DE_OFERTA: Duration = Duration::from_millis(50);

/// Separación mínima entre dos renovaciones forzadas del carnet propio provocadas por el rechazo
/// de un par (auto-cura del respondedor): un bróker malicioso no convierte cada rechazo en una
/// petición al panel.
pub const ENFRIAMIENTO_DE_RENOVACION_FORZADA: Duration = Duration::from_secs(60);

/// Nombres de los campos del `payload` de los mensajes del contrato 0.6.0. Un solo dueño: quien
/// lee o escribe uno de estos campos usa la constante, no el literal.
pub mod campos {
    /// `relay`, `relay_error`: destino (nodo a bróker).
    pub const TO: &str = "to";
    /// `relay`: emisor, puesto por el bróker (bróker a nodo).
    pub const FROM: &str = "from";
    /// `relay`: pregunta a la que pertenece la sesión.
    pub const ASK_ID: &str = "ask_id";
    /// `relay`, `relay_error`: sesión (16 bytes en base64url).
    pub const SESION: &str = "sesion";
    /// `relay`: fase de la trama.
    pub const FASE: &str = "fase";
    /// `relay`: suite de la sesión.
    pub const SUITE: &str = "suite";
    /// `relay`: suites que ofrece el iniciador, o las que admite quien rechaza una.
    pub const SUITES: &str = "suites";
    /// `relay`: mensaje Noise o registro cifrado, en base64url.
    pub const DATOS: &str = "datos";
    /// `relay` (aborto) y `relay_error`: código del fallo.
    pub const CODE: &str = "code";
    /// `relay` (aborto) y `relay_error`: texto opcional.
    pub const MESSAGE: &str = "message";
    /// `hello`, `offers`: capacidades del nodo.
    pub const CAPACIDADES: &str = "capacidades";
    /// `hello`: prueba de posesión de la clave del carnet.
    pub const PRUEBA: &str = "prueba";
    /// `hello.prueba` y la carga cifrada de los mensajes 2 y 3 del apretón: la firma, en base64url.
    pub const FIRMA: &str = "firma";
    /// Carga cifrada de los mensajes 2 y 3 del apretón: el carnet (JWT) de quien firma.
    pub const CARNET: &str = "carnet";
    /// Carga cifrada del mensaje 3 del apretón: el secreto de la pregunta, en base64url.
    pub const SECRETO_ASK: &str = "secreto_ask";
    /// Documento de entrega del relé: la lista de Sparks.
    pub const SPARKS: &str = "sparks";
    /// `challenge`, `reauth`: reto de un solo uso, en base64url.
    pub const NONCE: &str = "nonce";
    /// `ask`, `probe`: huella del secreto de la pregunta, en base64url.
    pub const ASK_TAG: &str = "ask_tag";
    /// `hello`: el carnet que se presenta.
    pub const ID_TOKEN: &str = "id_token";
    /// `hello`, `ask`: espacio de embeddings del nodo.
    pub const EMBEDDER_ID: &str = "embedder_id";
    /// `hello`: versión del motor (opcional).
    pub const ENGRAM_VERSION: &str = "engram_version";
    /// `welcome`, `no_offer`, `offers`: identificador de conexión.
    pub const PEER_ID: &str = "peer_id";
    /// `welcome`, `no_offer`, `offers`, `usage` (como `from`/`to`): dueño de un nodo.
    pub const OWNER: &str = "owner";
    /// `welcome`: corte entre empresas, según el bróker (solo cosmético en el nodo).
    pub const TENANT: &str = "tenant";
    /// `ask`, `probe`: el vector de la pregunta.
    pub const Q_EMBEDDING: &str = "q_embedding";
    /// `ask_ack`: tamaño de la audiencia.
    pub const AUDIENCIA: &str = "audiencia";
    /// `match`: si hay candidatos.
    pub const TENGO: &str = "tengo";
    /// `match`, `offers`, `usage`: cuántos.
    pub const N: &str = "n";
    /// `match`, `offers`: mejor similitud.
    pub const BEST_SIM: &str = "best_sim";
    /// `usage`: si el consumidor avaló.
    pub const ENDORSED: &str = "endorsed";
    /// `reauth`: plazo que da el bróker.
    pub const PLAZO_MS: &str = "plazo_ms";
}

/// Tipos de mensaje del protocolo (`MSG`). Cerrado a propósito: añadir uno no compila hasta que
/// cada `match` sin comodín lo atiende.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TipoMensaje {
    /// Nodo a bróker: presencia y credencial. Un `hello` posterior es RE-AUTENTICACIÓN.
    Hello,
    /// Bróker a nodo: presencia aceptada.
    Welcome,
    /// Bróker a nodo: reto de un solo uso, nada más abrir el WebSocket, que el `hello` firma para
    /// probar la posesión de la clave del carnet.
    Challenge,
    /// Bróker a nodo: «tu carnet venció, manda un `hello` fresco».
    Reauth,
    /// Nodo a bróker: pregunta con el vector.
    Ask,
    /// Bróker a audiencia: la pregunta.
    Probe,
    /// Peer a bróker: respuesta cero-contenido.
    Match,
    /// Bróker a asker: peer con coincidencia.
    Offers,
    /// Bróker a asker: tamaño de la audiencia.
    AskAck,
    /// Bróker a asker: un peer de la audiencia no tiene nada o se fue.
    NoOffer,
    /// Trama del relé cifrado entre dos nodos a través del bróker (apretón, datos o aborto).
    Relay,
    /// Bróker a nodo: el relé no pudo entregar o aceptar una trama.
    RelayError,
    /// Recibo de consumo al bróker.
    Usage,
    /// Error de control.
    Error,
}

impl TipoMensaje {
    /// Los catorce tipos, en el orden del contrato.
    pub const TODOS: [TipoMensaje; 14] = [
        TipoMensaje::Hello,
        TipoMensaje::Welcome,
        TipoMensaje::Challenge,
        TipoMensaje::Reauth,
        TipoMensaje::Ask,
        TipoMensaje::Probe,
        TipoMensaje::Match,
        TipoMensaje::Offers,
        TipoMensaje::AskAck,
        TipoMensaje::NoOffer,
        TipoMensaje::Relay,
        TipoMensaje::RelayError,
        TipoMensaje::Usage,
        TipoMensaje::Error,
    ];

    /// El nombre del tipo en el cable (`type`).
    pub fn como_texto(self) -> &'static str {
        match self {
            TipoMensaje::Hello => "hello",
            TipoMensaje::Welcome => "welcome",
            TipoMensaje::Challenge => "challenge",
            TipoMensaje::Reauth => "reauth",
            TipoMensaje::Ask => "ask",
            TipoMensaje::Probe => "probe",
            TipoMensaje::Match => "match",
            TipoMensaje::Offers => "offers",
            TipoMensaje::AskAck => "ask_ack",
            TipoMensaje::NoOffer => "no_offer",
            TipoMensaje::Relay => "relay",
            TipoMensaje::RelayError => "relay_error",
            TipoMensaje::Usage => "usage",
            TipoMensaje::Error => "error",
        }
    }

    /// El tipo con ese nombre de cable (`isKnownType`); `None` si no es del contrato.
    pub fn desde_texto(texto: &str) -> Option<TipoMensaje> {
        TipoMensaje::TODOS
            .into_iter()
            .find(|t| t.como_texto() == texto)
    }
}

/// Códigos de cierre WebSocket del bróker (`CIERRE`). Rango 4000-4999: el RFC 6455 lo reserva para
/// uso privado de la aplicación. El nodo elige qué hacer por el código, nunca por el texto: un
/// carnet vencido se arregla renovando y un nodo dado de baja necesita una persona.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodigoDeCierre {
    /// El carnet venció y no llegó un `hello` fresco en plazo (4001).
    CarnetCaducado,
    /// El panel dio de baja este nodo (4003).
    Revocado,
    /// La prueba de posesión del `hello` falta o no valida (4004). Un solo código para todo fallo
    /// de la prueba: el motivo concreto sería un oráculo para quien intenta suplantar un carnet.
    PruebaInvalida,
}

impl CodigoDeCierre {
    /// El código numérico del cierre.
    pub fn como_codigo(self) -> u16 {
        match self {
            CodigoDeCierre::CarnetCaducado => 4001,
            CodigoDeCierre::Revocado => 4003,
            CodigoDeCierre::PruebaInvalida => 4004,
        }
    }

    /// El cierre con ese código; `None` para cualquier otro (cierre ordinario).
    pub fn desde_codigo(codigo: u16) -> Option<CodigoDeCierre> {
        [
            CodigoDeCierre::CarnetCaducado,
            CodigoDeCierre::Revocado,
            CodigoDeCierre::PruebaInvalida,
        ]
        .into_iter()
        .find(|c| c.como_codigo() == codigo)
    }

    /// Token del campo `reason` del cierre (`CIERRE_MOTIVO`): corto y estable, no una frase (el
    /// RFC limita el motivo a 123 bytes y el texto humano lo redacta el nodo).
    pub fn motivo(self) -> &'static str {
        match self {
            CodigoDeCierre::CarnetCaducado => "carnet_caducado",
            CodigoDeCierre::Revocado => "revocado",
            CodigoDeCierre::PruebaInvalida => "prueba_invalida",
        }
    }
}

/// Códigos de `reauth` y del `aborto` del relé (`RECHAZO`). Un solo valor a propósito: solo se
/// devuelve el motivo que el otro extremo puede arreglar por su cuenta y en el acto; lo demás se
/// aborta en silencio (fail-closed, cero oráculo sobre la política de admisión).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodigoDeRechazo {
    /// Tu carnet ha expirado: renuévalo y reintenta.
    CarnetCaducado,
}

impl CodigoDeRechazo {
    /// El código en el cable.
    pub fn como_texto(self) -> &'static str {
        match self {
            CodigoDeRechazo::CarnetCaducado => "carnet_caducado",
        }
    }

    /// El código con ese nombre; `None` si no es del contrato.
    pub fn desde_texto(texto: &str) -> Option<CodigoDeRechazo> {
        [CodigoDeRechazo::CarnetCaducado]
            .into_iter()
            .find(|c| c.como_texto() == texto)
    }
}

/// Por qué no se pudo construir o leer un sobre. El `Display` es EL de Node (`protocol.*`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorProtocolo {
    /// `makeMessage` con un tipo que no es del contrato.
    TipoDesconocidoAlConstruir(String),
    /// El texto recibido no es JSON.
    JsonInvalido,
    /// El JSON es `null`, un escalar o una lista.
    NoEsUnObjeto,
    /// `type` ausente, no textual o desconocido; lleva `String(obj.type)` como lo pintaba Node.
    TipoDesconocido(String),
    /// `payload` ausente, nulo o escalar.
    FaltaPayload,
}

impl fmt::Display for ErrorProtocolo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorProtocolo::TipoDesconocidoAlConstruir(t) => {
                write!(f, "protocol.makeMessage: tipo desconocido \"{t}\"")
            }
            ErrorProtocolo::JsonInvalido => write!(f, "protocol.parseMessage: JSON inválido"),
            ErrorProtocolo::NoEsUnObjeto => {
                write!(f, "protocol.parseMessage: el mensaje no es un objeto")
            }
            ErrorProtocolo::TipoDesconocido(t) => {
                write!(f, "protocol.parseMessage: tipo desconocido \"{t}\"")
            }
            ErrorProtocolo::FaltaPayload => write!(f, "protocol.parseMessage: falta payload"),
        }
    }
}

impl std::error::Error for ErrorProtocolo {}

/// Sobre común de todo mensaje: `{"v","type","id"?,"payload"}`.
#[derive(Debug, Clone, PartialEq)]
pub struct Sobre {
    /// Versión declarada por quien lo envía (la propia si faltaba o no era texto).
    pub version: String,
    /// Tipo del mensaje.
    pub tipo: TipoMensaje,
    /// Id de correlación. Cualquier JSON si viene de fuera; `None` si faltaba (distinto de `null`).
    pub id: Option<Valor>,
    /// Carga. Un objeto o una lista: `parseMessage` solo exige `typeof === 'object'`.
    pub payload: Valor,
}

impl Sobre {
    /// Sobre nuevo con la versión propia (`makeMessage`). El tipo ya es del contrato: el rechazo de
    /// un tipo desconocido es de [`construir_sobre`], que parte de texto.
    pub fn nuevo(tipo: TipoMensaje, payload: Valor, id: Option<Valor>) -> Sobre {
        Sobre {
            version: VERSION_DEL_PROTOCOLO.to_string(),
            tipo,
            id,
            payload,
        }
    }

    /// El sobre como JSON con el orden de claves de `makeMessage` (`v`, `type`, `payload`, `id`),
    /// que es el que sale al cable; `id` solo si existe.
    pub fn a_json(&self) -> Valor {
        let mut o = Objeto::new();
        o.insertar("v", Valor::Texto(self.version.clone()));
        o.insertar("type", Valor::Texto(self.tipo.como_texto().to_string()));
        o.insertar("payload", self.payload.clone());
        if let Some(id) = &self.id {
            o.insertar("id", id.clone());
        }
        Valor::Objeto(o)
    }

    /// El texto de la trama (`encode`).
    ///
    /// # Errors
    /// Solo [`ErrorJson`] por anidamiento excesivo de un `payload` construido a mano.
    pub fn codificar(&self) -> Result<String, ErrorJson> {
        escribir(&self.a_json())
    }
}

/// Construye un sobre desde el nombre de tipo en texto (`makeMessage`).
///
/// # Errors
/// [`ErrorProtocolo::TipoDesconocidoAlConstruir`] si `tipo` no es del contrato.
pub fn construir_sobre(
    tipo: &str,
    payload: Valor,
    id: Option<Valor>,
) -> Result<Sobre, ErrorProtocolo> {
    let Some(tipo_conocido) = TipoMensaje::desde_texto(tipo) else {
        return Err(ErrorProtocolo::TipoDesconocidoAlConstruir(tipo.to_string()));
    };
    Ok(Sobre::nuevo(tipo_conocido, payload, id))
}

/// Lee y valida la FORMA de un mensaje entrante, no su semántica (`parseMessage`).
///
/// Replica las rarezas de Node: `payload` puede ser una lista (`typeof [] === 'object'`); `v` no
/// textual se sustituye por la versión propia; `id` se conserva tal cual venga.
///
/// # Errors
/// El primero de [`ErrorProtocolo`] que aplique, en el orden de Node: JSON, objeto, tipo, carga.
pub fn leer_sobre(crudo: &str) -> Result<Sobre, ErrorProtocolo> {
    let obj = leer(crudo).map_err(|_| ErrorProtocolo::JsonInvalido)?;
    let Valor::Objeto(campos) = &obj else {
        return Err(ErrorProtocolo::NoEsUnObjeto);
    };
    let tipo = campos
        .obtener("type")
        .and_then(Valor::como_texto)
        .and_then(TipoMensaje::desde_texto);
    let Some(tipo) = tipo else {
        // `obj.type` interpolado como lo hace una plantilla de JS: ausente es `undefined`.
        let como_se_pinta = campos
            .obtener("type")
            .map_or_else(|| "undefined".to_string(), a_cadena_js);
        return Err(ErrorProtocolo::TipoDesconocido(como_se_pinta));
    };
    let payload = match campos.obtener("payload") {
        Some(p @ (Valor::Objeto(_) | Valor::Lista(_))) => p.clone(),
        Some(Valor::Nulo | Valor::Booleano(_) | Valor::Numero(_) | Valor::Texto(_)) | None => {
            return Err(ErrorProtocolo::FaltaPayload)
        }
    };
    let version = match campos.obtener("v").and_then(Valor::como_texto) {
        Some(v) => v.to_string(),
        None => VERSION_DEL_PROTOCOLO.to_string(),
    };
    Ok(Sobre {
        version,
        tipo,
        id: campos.obtener("id").cloned(),
        payload,
    })
}

/// Como [`leer_sobre`] sobre los bytes de una trama: `Buffer.toString('utf8')` sustituye lo que no
/// es UTF-8 por U+FFFD y el JSON se lee después.
///
/// # Errors
/// Los de [`leer_sobre`].
pub fn leer_sobre_de_bytes(crudo: &[u8]) -> Result<Sobre, ErrorProtocolo> {
    leer_sobre(&String::from_utf8_lossy(crudo))
}

/// ¿Hablan los dos nodos el mismo espacio de embeddings (`sameEmbeddingSpace`)? Vectores de
/// embedders distintos NO son comparables; un id vacío no identifica ningún espacio.
pub fn mismo_espacio_de_embeddings(a: &str, b: &str) -> bool {
    !a.is_empty() && a == b
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn los_milisegundos_saturan() {
        assert_eq!(milisegundos(Duration::from_secs(10)), 10_000);
        assert_eq!(milisegundos(Duration::MAX), u64::MAX);
    }
    use crate::json::objeto;

    #[test]
    fn los_catorce_tipos_se_reconocen_por_su_nombre() {
        assert_eq!(TipoMensaje::TODOS.len(), 14);
        for t in TipoMensaje::TODOS {
            assert_eq!(TipoMensaje::desde_texto(t.como_texto()), Some(t));
        }
        assert_eq!(TipoMensaje::desde_texto("nope"), None);
        assert_eq!(TipoMensaje::desde_texto("HELLO"), None);
    }

    /// Vectores escritos a mano desde la especificación (3.7): los tipos nuevos y sus nombres.
    #[test]
    fn los_tipos_nuevos_tienen_el_nombre_de_la_especificacion() {
        assert_eq!(TipoMensaje::Relay.como_texto(), "relay");
        assert_eq!(TipoMensaje::RelayError.como_texto(), "relay_error");
        assert_eq!(TipoMensaje::Challenge.como_texto(), "challenge");
        assert_eq!(
            TipoMensaje::desde_texto("challenge"),
            Some(TipoMensaje::Challenge)
        );
    }

    /// La retirada de 5.6: sin WebRTC ni DataChannel, esos nombres ya no son del contrato y un
    /// sobre con ellos se rechaza como cualquier tipo desconocido.
    #[test]
    fn los_tipos_retirados_ya_no_se_reconocen() {
        for retirado in [
            "rtc_offer",
            "rtc_answer",
            "rtc_ice",
            "rtc_reject",
            "deliver",
            "endorse",
        ] {
            assert_eq!(TipoMensaje::desde_texto(retirado), None, "{retirado}");
            let trama = format!(r#"{{"type":"{retirado}","payload":{{}}}}"#);
            assert_eq!(
                leer_sobre(&trama).unwrap_err(),
                ErrorProtocolo::TipoDesconocido(retirado.to_string())
            );
        }
    }

    /// Sobres de 0.6.0 escritos a mano: orden de claves y versión exactos, y vuelta a leer.
    #[test]
    fn los_sobres_nuevos_salen_y_se_leen_como_dice_la_especificacion() {
        let reto = objeto([("nonce", Valor::Texto("x".repeat(CARACTERES_DEL_ASK_TAG)))]);
        let challenge = Sobre::nuevo(TipoMensaje::Challenge, reto, None);
        assert_eq!(
            challenge.codificar().unwrap(),
            format!(
                r#"{{"v":"0.6.0","type":"challenge","payload":{{"nonce":"{}"}}}}"#,
                "x".repeat(43)
            )
        );
        let relay = construir_sobre(
            "relay",
            objeto([
                ("to", Valor::Texto("p1".into())),
                ("fase", Valor::Texto("aborto".into())),
            ]),
            None,
        )
        .unwrap();
        assert_eq!(
            relay.codificar().unwrap(),
            r#"{"v":"0.6.0","type":"relay","payload":{"to":"p1","fase":"aborto"}}"#
        );
        let leido =
            leer_sobre(r#"{"v":"0.6.0","type":"relay_error","payload":{"code":"no_peer"}}"#)
                .unwrap();
        assert_eq!(leido.tipo, TipoMensaje::RelayError);
        // El `hello` y el `ask` de 0.6.0 siguen siendo los de siempre con campos de más: un
        // extremo viejo los ignora (el contrato es aditivo).
        let hello = leer_sobre(
            r#"{"v":"0.6.0","type":"hello","payload":{"id_token":"t","capacidades":["relay/1"],"prueba":{"firma":"f"}}}"#,
        )
        .unwrap();
        assert_eq!(hello.tipo, TipoMensaje::Hello);
        assert_eq!(
            hello.payload.campo(campos::CAPACIDADES),
            Some(&Valor::Lista(vec![Valor::Texto(CAPACIDAD_RELE.into())]))
        );
        assert!(hello
            .payload
            .campo(campos::PRUEBA)
            .and_then(|p| p.campo(campos::FIRMA))
            .is_some());
    }

    /// Los topes del cable, con el valor EXACTO de la especificación (2.2 y 3.6).
    #[test]
    fn los_topes_del_cable_son_los_de_la_especificacion() {
        assert_eq!(TOPE_TRAMA_RELE, 98_304);
        assert_eq!((MIN_DATOS_RELE, MAX_DATOS_RELE), (1, 65_535));
        assert_eq!((MIN_ASK_ID, MAX_ASK_ID), (1, 128));
        assert_eq!(MAX_CARGA_APRETON, 20_480);
        assert_eq!(MAX_REGISTRO, 16_384);
        assert_eq!(MAX_DOCUMENTO, 262_144);
        assert_eq!(MAX_REGISTROS_POR_SENTIDO, 64);
        assert_eq!(MAX_BYTES_DE_MENSAJE, 200);
        assert_eq!(MAX_BYTES_DE_MOTIVO, 123);
        assert_eq!(MAX_SUITES_OFRECIDAS, 8);
        assert_eq!(MAX_BYTES_DE_SUITE, 255);
        assert_eq!((BYTES_DE_SESION, CARACTERES_DE_SESION), (16, 22));
        assert_eq!(BYTES_DEL_RETO, 32);
        assert_eq!(BYTES_DE_LA_PRUEBA, 64);
        assert_eq!(CARACTERES_DEL_ASK_TAG, 43);
        assert_eq!(PLAZO_RETO_NODO, Duration::from_secs(5));
        assert_eq!(CAPACIDAD_RELE, "relay/1");
        assert_eq!(VERSION_DEL_PROTOCOLO, "0.6.0");
        // Los largos en base64url sin relleno de las tallas fijas.
        assert_eq!(CARACTERES_DE_SESION, (BYTES_DE_SESION * 8).div_ceil(6));
        assert_eq!(CARACTERES_DEL_ASK_TAG, (32usize * 8).div_ceil(6));
    }

    #[test]
    fn nombres_de_campo_del_cable() {
        let nombres = [
            (campos::TO, "to"),
            (campos::FROM, "from"),
            (campos::ASK_ID, "ask_id"),
            (campos::SESION, "sesion"),
            (campos::FASE, "fase"),
            (campos::SUITE, "suite"),
            (campos::SUITES, "suites"),
            (campos::DATOS, "datos"),
            (campos::CODE, "code"),
            (campos::MESSAGE, "message"),
            (campos::CAPACIDADES, "capacidades"),
            (campos::PRUEBA, "prueba"),
            (campos::FIRMA, "firma"),
            (campos::NONCE, "nonce"),
            (campos::ASK_TAG, "ask_tag"),
        ];
        for (constante, literal) in nombres {
            assert_eq!(constante, literal);
        }
    }

    #[test]
    fn construir_y_leer_conservan_tipo_carga_y_vector() {
        let payload = objeto([(
            "q_embedding",
            Valor::Lista(vec![Valor::Numero(0.1), Valor::Numero(0.2)]),
        )]);
        let s = construir_sobre("ask", payload.clone(), Some(Valor::Texto("x".into()))).unwrap();
        let trama = s.codificar().unwrap();
        assert_eq!(
            trama,
            r#"{"v":"0.6.0","type":"ask","payload":{"q_embedding":[0.1,0.2]},"id":"x"}"#
        );
        let leido = leer_sobre(&trama).unwrap();
        assert_eq!(leido.tipo, TipoMensaje::Ask);
        assert_eq!(leido.payload, payload);
        assert_eq!(leido.id, Some(Valor::Texto("x".into())));
    }

    #[test]
    fn rechazos_con_el_texto_de_node() {
        let msg = |c: &str| leer_sobre(c).unwrap_err().to_string();
        assert_eq!(msg("{no json"), "protocol.parseMessage: JSON inválido");
        assert_eq!(
            msg("[1]"),
            "protocol.parseMessage: el mensaje no es un objeto"
        );
        assert_eq!(
            msg("null"),
            "protocol.parseMessage: el mensaje no es un objeto"
        );
        assert_eq!(
            msg(r#"{"type":"xyz","payload":{}}"#),
            "protocol.parseMessage: tipo desconocido \"xyz\""
        );
        assert_eq!(
            msg(r#"{"payload":{}}"#),
            "protocol.parseMessage: tipo desconocido \"undefined\""
        );
        assert_eq!(
            msg(r#"{"type":[1,null,2],"payload":{}}"#),
            "protocol.parseMessage: tipo desconocido \"1,,2\""
        );
        assert_eq!(
            msg(r#"{"type":"ask"}"#),
            "protocol.parseMessage: falta payload"
        );
        assert_eq!(
            msg(r#"{"type":"ask","payload":null}"#),
            "protocol.parseMessage: falta payload"
        );
        assert_eq!(
            construir_sobre("zzz", Valor::Nulo, None)
                .unwrap_err()
                .to_string(),
            "protocol.makeMessage: tipo desconocido \"zzz\""
        );
    }

    #[test]
    fn rarezas_replicadas() {
        // Una lista cuenta como carga, `v` no textual vale la versión propia y `id: null` se conserva.
        let s = leer_sobre(r#"{"v":3,"type":"ask","id":null,"payload":[1]}"#).unwrap();
        assert_eq!(s.version, "0.6.0");
        assert_eq!(s.id, Some(Valor::Nulo));
        assert_eq!(s.payload, Valor::Lista(vec![Valor::Numero(1.0)]));
        // La versión recibida no se compara.
        assert_eq!(
            leer_sobre(r#"{"v":"9.9.9","type":"error","payload":{}}"#)
                .unwrap()
                .version,
            "9.9.9"
        );
    }

    #[test]
    fn mismo_espacio() {
        assert!(mismo_espacio_de_embeddings("q:1024", "q:1024"));
        assert!(!mismo_espacio_de_embeddings("q:1024", "e5"));
        assert!(!mismo_espacio_de_embeddings("", ""));
    }

    #[test]
    fn cierres_y_rechazos() {
        assert_eq!(
            CodigoDeCierre::desde_codigo(4001),
            Some(CodigoDeCierre::CarnetCaducado)
        );
        assert_eq!(
            CodigoDeCierre::desde_codigo(4003).map(CodigoDeCierre::motivo),
            Some("revocado")
        );
        // 4004 es de 0.6.0: Node no lo conoce, así que solo lo cubre esta prueba.
        assert_eq!(
            CodigoDeCierre::desde_codigo(4004),
            Some(CodigoDeCierre::PruebaInvalida)
        );
        assert_eq!(CodigoDeCierre::PruebaInvalida.motivo(), "prueba_invalida");
        assert_eq!(CodigoDeCierre::desde_codigo(1000), None);
        assert_eq!(
            CodigoDeRechazo::desde_texto("carnet_caducado"),
            Some(CodigoDeRechazo::CarnetCaducado)
        );
        assert_eq!(CodigoDeRechazo::desde_texto("x"), None);
    }
}
