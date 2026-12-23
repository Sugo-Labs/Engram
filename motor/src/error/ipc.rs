//! Errores de la comunicación entre procesos: tubería con el demonio, arranque del demonio
//! y servidor MCP.
//!
//! Familia propia porque comparten el contrato de transporte (`docs/daemon-ipc.md`): códigos
//! remotos tipados, y fallos de arranque que se distinguen de los que viajan dentro de una
//! petición.

use std::fmt;

use super::cifra::ErrorCifra;
use super::entorno::ErrorRutas;

/// Fallo de la tubería con el demonio: los códigos REMOTOS del contrato
/// (`docs/daemon-ipc.md` §5) y los LOCALES del transporte, como variantes tipadas.
///
/// Por qué variantes y no un texto: el llamador decide por el código (reintentar,
/// caer al modo directo, avisar al usuario) y comparar cadenas es la forma de
/// romperlo en silencio con una errata. Cada variante guarda el mensaje humano del
/// contrato, que NO se parsea. [`ErrorTuberia::Desconocido`] conserva tal cual un
/// código remoto fuera del catálogo (un demonio más nuevo): perderlo en un
/// `Internal` escondería información al diagnosticar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorTuberia {
    /// Remoto: token o prueba inválidos, o método antes de `auth`.
    Unauthorized(String),
    /// Remoto: petición mal formada. Es un fallo del cliente: no se reintenta.
    BadRequest(String),
    /// Remoto: la política del servidor prohíbe una petición válida.
    Forbidden(String),
    /// Remoto: herramienta no registrada.
    UnknownTool(String),
    /// Remoto: hook no registrado.
    UnknownHook(String),
    /// Remoto: el manejador falló fuera del despacho de herramientas.
    ToolError(String),
    /// Remoto: el demonio rechaza por presión (reservado en la v1).
    Overloaded(String),
    /// Remoto, SOLO del demonio de Rust durante la migración: el método existe en el contrato pero
    /// todavía no está portado (necesita la base de datos o los modelos). El demonio de Node jamás
    /// lo emite, así que un cliente nunca puede confundirlo con un fallo real: es la señal de
    /// «esta pieza no está lista», no «el demonio se ha roto» (`internal`) ni «no existe»
    /// (`unknown_tool`, `bad_request`). Desaparece cuando se porte el último método.
    NotImplemented(String),
    /// Remoto: la petición llegó durante un cierre limpio (sabemos que NO se ejecutó).
    ShuttingDown(String),
    /// Remoto: cualquier otro fallo del demonio.
    Internal(String),
    /// Local: no hay demonio (sin token, sin extremo o no responde).
    SinDaemon(String),
    /// Local: el demonio que se lanzó no llegó a servir porque otro tiene ya la base
    /// ([`ErrorDemonio::BaseOcupada`]).
    BaseOcupada(String),
    /// Local: no hay conexión viva al enviar (sabemos que la petición NO salió).
    SinConexion(String),
    /// Local: la conexión murió con la petición en vuelo (entrega ambigua).
    ConexionCaida(String),
    /// Local: se agotó el tiempo esperando.
    Timeout(String),
    /// Local: el demonio habla un `proto` mayor que el que entiende este cliente.
    ProtoIncompatible(String),
    /// Código remoto fuera del catálogo conocido.
    Desconocido {
        /// Código tal cual lo envió el demonio.
        codigo: String,
        /// Mensaje humano del demonio.
        mensaje: String,
    },
}

/// Tabla ÚNICA de códigos de [`ErrorTuberia`]: de ella salen `codigo` y `desde_codigo`, de modo que
/// añadir una variante en un solo sitio las mantiene inversas por construcción. Antes eran dos
/// `match` escritos a mano y una errata en uno de ellos hacía que un código remoto conocido cayera
/// en `Desconocido` sin que nada lo notase. Los `remotos` son los que el demonio emite (y por tanto
/// los únicos que `desde_codigo` reconstruye); los `locales` solo los fabrica el transporte.
macro_rules! tabla_de_codigos {
    (
        remotos: { $($remota:ident => $codigo_remoto:literal),+ $(,)? },
        locales: { $($local:ident => $codigo_local:literal),+ $(,)? } $(,)?
    ) => {
        impl ErrorTuberia {
            /// Código estable del contrato (`unauthorized`, `sin_daemon`...).
            pub fn codigo(&self) -> &str {
                match self {
                    $(ErrorTuberia::$remota(_) => $codigo_remoto,)+
                    $(ErrorTuberia::$local(_) => $codigo_local,)+
                    ErrorTuberia::Desconocido { codigo, .. } => codigo,
                }
            }

            /// Construye la variante a partir del `error.code` / `error.message` de una
            /// respuesta del demonio. Un código fuera del catálogo (incluidos los locales,
            /// que el demonio jamás emite) acaba en [`ErrorTuberia::Desconocido`].
            pub fn desde_codigo(codigo: &str, mensaje: impl Into<String>) -> Self {
                let m = mensaje.into();
                match codigo {
                    $($codigo_remoto => ErrorTuberia::$remota(m),)+
                    otro => ErrorTuberia::Desconocido {
                        codigo: otro.to_string(),
                        mensaje: m,
                    },
                }
            }
        }
    };
}

tabla_de_codigos! {
    remotos: {
        Unauthorized => "unauthorized",
        BadRequest => "bad_request",
        Forbidden => "forbidden",
        UnknownTool => "unknown_tool",
        UnknownHook => "unknown_hook",
        ToolError => "tool_error",
        Overloaded => "overloaded",
        NotImplemented => "not_implemented",
        ShuttingDown => "shutting_down",
        Internal => "internal",
    },
    locales: {
        SinDaemon => "sin_daemon",
        BaseOcupada => "base_ocupada",
        SinConexion => "sin_conexion",
        ConexionCaida => "conexion_caida",
        Timeout => "timeout",
        ProtoIncompatible => "proto_incompatible",
    },
}

impl ErrorTuberia {
    /// Mensaje humano (no se parsea).
    pub fn mensaje(&self) -> &str {
        match self {
            ErrorTuberia::Unauthorized(m)
            | ErrorTuberia::BadRequest(m)
            | ErrorTuberia::Forbidden(m)
            | ErrorTuberia::UnknownTool(m)
            | ErrorTuberia::UnknownHook(m)
            | ErrorTuberia::ToolError(m)
            | ErrorTuberia::Overloaded(m)
            | ErrorTuberia::NotImplemented(m)
            | ErrorTuberia::ShuttingDown(m)
            | ErrorTuberia::Internal(m)
            | ErrorTuberia::SinDaemon(m)
            | ErrorTuberia::BaseOcupada(m)
            | ErrorTuberia::SinConexion(m)
            | ErrorTuberia::ConexionCaida(m)
            | ErrorTuberia::Timeout(m)
            | ErrorTuberia::ProtoIncompatible(m) => m,
            ErrorTuberia::Desconocido { mensaje, .. } => mensaje,
        }
    }

    /// Cierto si la política del contrato (§5) permite reintentar contra un demonio
    /// nuevo: SOLO cuando consta que el demonio NO ejecutó la llamada (fallo al
    /// conectar o escribir, o rechazo explícito `shutting_down`). `timeout` y
    /// `conexion_caida` NO: la llamada estaba en vuelo y pudo ser una mutación no
    /// idempotente (`remember`, `mark_useful`) ejecutada justo antes de morir;
    /// repetirla a ciegas la duplicaría.
    pub fn reintentable(&self) -> bool {
        matches!(
            self,
            ErrorTuberia::SinConexion(_)
                | ErrorTuberia::SinDaemon(_)
                | ErrorTuberia::BaseOcupada(_)
                | ErrorTuberia::ShuttingDown(_)
        )
    }
}

impl fmt::Display for ErrorTuberia {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.codigo(), self.mensaje())
    }
}

impl std::error::Error for ErrorTuberia {}

/// Fallo irrecuperable del arranque del demonio (`engram demonio`).
///
/// Solo cubre lo que impide arrancar: lo que falla DENTRO de una petición viaja al cliente como
/// error de protocolo ([`ErrorTuberia`]) y el demonio sigue vivo. Los códigos de texto son los
/// del demonio de Node (`YA_CORRIENDO`, `ENDPOINT_AJENO`, `TOKEN_INSEGURO`) porque salen en
/// el registro y los lee quien diagnostica.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorDemonio {
    /// Ya hay un demonio propio vivo en el extremo (salida limpia con código 0, no es una avería).
    YaCorriendo(String),
    /// El extremo está ocupado por un proceso que no prueba conocer el testigo: no se toca.
    EndpointAjeno(String),
    /// Otro demonio ya posee esta base (cerrojo del sistema sobre el fichero hermano), llegado por
    /// otra ruta o con otro usuario: no se abre dos veces.
    BaseOcupada(String),
    /// No se pudo crear el testigo de forma segura (posible manipulación o carrera).
    TestigoInseguro(String),
    /// No se pudo abrir el punto de conexión por otra causa, o el estado de arranque es inválido.
    Arranque(String),
}

impl ErrorDemonio {
    /// Código de texto estable (el del demonio de Node).
    pub fn codigo(&self) -> &'static str {
        match self {
            ErrorDemonio::YaCorriendo(_) => "YA_CORRIENDO",
            ErrorDemonio::EndpointAjeno(_) => "ENDPOINT_AJENO",
            ErrorDemonio::BaseOcupada(_) => "BASE_OCUPADA",
            ErrorDemonio::TestigoInseguro(_) => "TOKEN_INSEGURO",
            ErrorDemonio::Arranque(_) => "ARRANQUE",
        }
    }

    /// Mensaje humano.
    pub fn mensaje(&self) -> &str {
        match self {
            ErrorDemonio::YaCorriendo(m)
            | ErrorDemonio::BaseOcupada(m)
            | ErrorDemonio::EndpointAjeno(m)
            | ErrorDemonio::TestigoInseguro(m)
            | ErrorDemonio::Arranque(m) => m,
        }
    }
}

impl fmt::Display for ErrorDemonio {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.codigo(), self.mensaje())
    }
}

impl std::error::Error for ErrorDemonio {}

#[cfg(test)]
mod pruebas_tuberia {
    use super::*;

    #[test]
    fn codigos_de_ida_y_vuelta() {
        for codigo in [
            "unauthorized",
            "bad_request",
            "forbidden",
            "unknown_tool",
            "unknown_hook",
            "tool_error",
            "overloaded",
            "not_implemented",
            "shutting_down",
            "internal",
        ] {
            let e = ErrorTuberia::desde_codigo(codigo, "m");
            assert_eq!(e.codigo(), codigo);
            assert_eq!(e.mensaje(), "m");
        }
        let raro = ErrorTuberia::desde_codigo("nuevo_codigo", "x");
        assert_eq!(raro.codigo(), "nuevo_codigo");
        assert!(matches!(raro, ErrorTuberia::Desconocido { .. }));
    }

    #[test]
    fn solo_se_reintenta_lo_que_no_llego_a_ejecutarse() {
        let m = || "m".to_string();
        assert!(ErrorTuberia::SinConexion(m()).reintentable());
        assert!(ErrorTuberia::SinDaemon(m()).reintentable());
        assert!(ErrorTuberia::BaseOcupada(m()).reintentable());
        assert!(ErrorTuberia::ShuttingDown(m()).reintentable());
        assert!(!ErrorTuberia::ConexionCaida(m()).reintentable());
        assert!(!ErrorTuberia::Timeout(m()).reintentable());
        assert!(!ErrorTuberia::Unauthorized(m()).reintentable());
        assert!(!ErrorTuberia::BadRequest(m()).reintentable());
        assert!(!ErrorTuberia::Internal(m()).reintentable());
    }

    #[test]
    fn los_codigos_locales_tienen_su_texto() {
        assert_eq!(ErrorTuberia::SinDaemon("x".into()).codigo(), "sin_daemon");
        assert_eq!(
            ErrorTuberia::BaseOcupada("x".into()).codigo(),
            "base_ocupada"
        );
        assert_eq!(
            ErrorTuberia::SinConexion("x".into()).codigo(),
            "sin_conexion"
        );
        assert_eq!(
            ErrorTuberia::ConexionCaida("x".into()).codigo(),
            "conexion_caida"
        );
        assert_eq!(ErrorTuberia::Timeout("x".into()).codigo(), "timeout");
        assert_eq!(
            ErrorTuberia::ProtoIncompatible("x".into()).codigo(),
            "proto_incompatible"
        );
    }
}

/// Fallo irrecuperable del servidor MCP (`engram mcp`).
///
/// Solo cubre lo que impide servir en absoluto: lo que falla DENTRO de una petición
/// (demonio ausente, herramienta desconocida...) viaja al cliente como respuesta MCP, no
/// como este error, y el servidor sigue vivo. No hay variante de E/S a propósito: un fallo de la
/// entrada o la salida estándar significa que el cliente se fue y no queda a quién contárselo
/// (ver `mcp::servidor::servir` y `mcp::salida`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorMcp {
    /// No se pudo deducir la raíz de instalación (de ella cuelgan `.env` y los skills).
    Rutas(ErrorRutas),
    /// El sistema no pudo dar bytes aleatorios para el identificador de sesión.
    Cifra(ErrorCifra),
}

impl fmt::Display for ErrorMcp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorMcp::Rutas(e) => write!(f, "no se pudo deducir la raíz de instalación: {e}"),
            ErrorMcp::Cifra(e) => write!(f, "no se pudo crear el identificador de sesión: {e}"),
        }
    }
}

impl std::error::Error for ErrorMcp {}
