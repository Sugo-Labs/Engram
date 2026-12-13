//! Capa JSON-RPC 2.0 del servidor MCP: de una línea de bytes a un mensaje tipado y de un
//! resultado a la línea que se escribe.
//!
//! Reproduce lo que hace en la práctica el `StdioServerTransport` del SDK oficial de MCP
//! (v1.30, el que usa el servidor de Node), porque es lo que ven los clientes:
//!
//! - Una línea que no es JSON (incluida la vacía) o que no encaja en el esquema estricto
//!   de mensaje del SDK (claves de más, `jsonrpc` distinto de `"2.0"`, `id` que no sea
//!   texto o entero seguro, `params` que no sea objeto...) se DESCARTA sin respuesta: el
//!   SDK la manda a su `onerror`, que aquí no existe. Por eso [`interpretar`] no devuelve
//!   un error sino [`Entrada::Ignorada`].
//! - Un mensaje con `id` es una petición; sin `id`, una notificación. Las respuestas que
//!   un cliente enviase (este servidor nunca pide nada) se tratan también como ignoradas.
//! - Las respuestas salen con las claves en el orden de `JSON.stringify` del SDK
//!   (`result`, `jsonrpc`, `id`; en errores `jsonrpc`, `id`, `error`), porque los clientes
//!   no dependen del orden pero la comparación byte a byte con Node sí.
//!
//! Puerta pública: [`Entrada`], [`Peticion`], [`Notificacion`], [`interpretar`],
//! [`respuesta`], [`respuesta_error`], [`notificacion`], [`objeto`] y los códigos de error.

use crate::compat_js::{es_entero_js, ENTERO_SEGURO_JS};
use crate::json::{self, Objeto, Valor};

/// El método no existe (JSON-RPC 2.0 §5.1).
pub const METODO_NO_ENCONTRADO: i64 = -32601;
/// Fallo interno del manejador. El SDK lo usa para todo lo que lanza algo que no es un
/// `McpError` con código propio, incluidos los errores de validación de parámetros.
pub const ERROR_INTERNO: i64 = -32603;

/// Una petición: lleva `id` y espera respuesta.
#[derive(Debug, Clone, PartialEq)]
pub struct Peticion {
    /// Identificador tal cual llegó (texto o entero), para devolverlo idéntico.
    pub id: Valor,
    /// Nombre del método (`tools/call`...).
    pub metodo: String,
    /// Parámetros, ya comprobado que son un objeto; `None` si no venían.
    pub params: Option<Valor>,
}

/// Una notificación: sin `id`, nunca se responde.
#[derive(Debug, Clone, PartialEq)]
pub struct Notificacion {
    /// Nombre del método (`notifications/initialized`...).
    pub metodo: String,
    /// Parámetros, ya comprobado que son un objeto; `None` si no venían.
    pub params: Option<Valor>,
}

/// Lo que sale de interpretar una línea de la entrada.
#[derive(Debug, Clone, PartialEq)]
pub enum Entrada {
    /// Petición válida.
    Peticion(Peticion),
    /// Notificación válida.
    Notificacion(Notificacion),
    /// No es JSON, no encaja en el esquema o es una respuesta: se descarta en silencio.
    Ignorada,
}

pub use crate::json::objeto;

/// Interpreta una línea de la entrada (sin el `\n`).
///
/// El `\r` final se quita como hace el SDK (`replace(/\r$/, '')`): los clientes de
/// Windows terminan las líneas en `\r\n`. Los bytes que no son UTF-8 se sustituyen por
/// U+FFFD (el `toString('utf8')` de Node).
pub fn interpretar(linea: &[u8]) -> Entrada {
    let texto = String::from_utf8_lossy(linea);
    let texto = texto.strip_suffix('\r').unwrap_or(&texto);
    let Ok(valor) = json::leer(texto) else {
        return Entrada::Ignorada;
    };
    clasificar(&valor)
}

/// Aplica el esquema estricto de mensaje del SDK a un valor ya leído.
fn clasificar(valor: &Valor) -> Entrada {
    let Valor::Objeto(o) = valor else {
        return Entrada::Ignorada;
    };
    if o.obtener("jsonrpc").and_then(Valor::como_texto) != Some("2.0") {
        return Entrada::Ignorada;
    }
    let Some(Valor::Texto(metodo)) = o.obtener("method") else {
        // Sin `method` solo puede ser una respuesta, que este servidor no espera.
        return Entrada::Ignorada;
    };
    let params = match o.obtener("params") {
        None => None,
        Some(p) if params_validos(p) => Some(p.clone()),
        Some(_) => return Entrada::Ignorada,
    };
    match o.obtener("id") {
        Some(id) if id_valido(id) && solo_claves(o, &["jsonrpc", "id", "method", "params"]) => {
            Entrada::Peticion(Peticion {
                id: id.clone(),
                metodo: metodo.clone(),
                params,
            })
        }
        // Con `id` pero inválido, o con claves de más: el esquema estricto lo rechaza.
        Some(_) => Entrada::Ignorada,
        None if solo_claves(o, &["jsonrpc", "method", "params"]) => {
            Entrada::Notificacion(Notificacion {
                metodo: metodo.clone(),
                params,
            })
        }
        None => Entrada::Ignorada,
    }
}

/// Cierto si todas las claves del objeto están entre las permitidas (`.strict()` de zod).
fn solo_claves(o: &Objeto, permitidas: &[&str]) -> bool {
    o.iter().all(|(k, _)| permitidas.contains(&k))
}

/// `id` de JSON-RPC según el SDK: texto o entero seguro (`z.number().int()`).
///
/// Único dueño de la regla: la cancelación (`requestId`, que es un id de petición) la reutiliza en
/// vez de repetirla, para que ambas no puedan divergir.
pub(crate) fn id_valido(id: &Valor) -> bool {
    match id {
        Valor::Texto(_) => true,
        Valor::Numero(n) => es_entero_js(*n) && n.abs() <= ENTERO_SEGURO_JS,
        _ => false,
    }
}

/// `params` según el esquema base: un objeto (no lista, no `null`) cuyo `_meta`, si está,
/// es otro objeto con `progressToken` de tipo texto o entero y `related-task` con
/// `taskId` de texto. El resto de claves se admite (esquema `loose`).
fn params_validos(params: &Valor) -> bool {
    let Valor::Objeto(p) = params else {
        return false;
    };
    let Some(meta) = p.obtener("_meta") else {
        return true;
    };
    let Valor::Objeto(m) = meta else {
        return false;
    };
    let token_ok = m.obtener("progressToken").is_none_or(id_valido);
    let tarea_ok = match m.obtener("io.modelcontextprotocol/related-task") {
        None => true,
        Some(Valor::Objeto(t)) => matches!(t.obtener("taskId"), Some(Valor::Texto(_))),
        Some(_) => false,
    };
    token_ok && tarea_ok
}

/// Respuesta de éxito: `{"result":...,"jsonrpc":"2.0","id":...}`.
pub fn respuesta(id: &Valor, resultado: Valor) -> Valor {
    objeto([
        ("result", resultado),
        ("jsonrpc", Valor::Texto("2.0".to_string())),
        ("id", id.clone()),
    ])
}

/// Respuesta de error: `{"jsonrpc":"2.0","id":...,"error":{"code":...,"message":...}}`.
pub fn respuesta_error(id: &Valor, codigo: i64, mensaje: &str) -> Valor {
    objeto([
        ("jsonrpc", Valor::Texto("2.0".to_string())),
        ("id", id.clone()),
        (
            "error",
            objeto([
                ("code", Valor::Numero(codigo as f64)),
                ("message", Valor::Texto(mensaje.to_string())),
            ]),
        ),
    ])
}

/// Notificación sin parámetros: `{"method":...,"jsonrpc":"2.0"}`.
pub fn notificacion(metodo: &str) -> Valor {
    objeto([
        ("method", Valor::Texto(metodo.to_string())),
        ("jsonrpc", Valor::Texto("2.0".to_string())),
    ])
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn pet(linea: &str) -> Peticion {
        match interpretar(linea.as_bytes()) {
            Entrada::Peticion(p) => p,
            otra => panic!("se esperaba una petición: {otra:?}"),
        }
    }

    #[test]
    fn peticion_basica_con_id_texto_y_numerico() {
        let p = pet(r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#);
        assert_eq!(p.id, Valor::Numero(7.0));
        assert_eq!(p.metodo, "ping");
        assert!(p.params.is_none());
        assert_eq!(
            pet(r#"{"jsonrpc":"2.0","id":"a","method":"ping"}"#).id,
            Valor::Texto("a".to_string())
        );
        // `1.0` es el entero 1 para JavaScript y para el SDK.
        assert_eq!(
            pet(r#"{"jsonrpc":"2.0","id":1.0,"method":"ping"}"#).id,
            Valor::Numero(1.0)
        );
    }

    #[test]
    fn sin_id_es_notificacion() {
        let e = interpretar(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        assert_eq!(
            e,
            Entrada::Notificacion(Notificacion {
                metodo: "notifications/initialized".to_string(),
                params: None
            })
        );
    }

    #[test]
    fn lo_que_el_sdk_descarta_se_ignora() {
        let casos: &[&str] = &[
            "",
            "   ",
            "no es json",
            "[]",
            "42",
            r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#,
            r#"{"id":1,"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":1.5,"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":true,"method":"ping"}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":5}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"ping","extra":1}"#,
            r#"{"jsonrpc":"2.0","method":"x","extra":1}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":[]}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":null}"#,
            r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":{"_meta":5}}"#,
            r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":1,"message":"x"}}"#,
        ];
        for c in casos {
            assert_eq!(interpretar(c.as_bytes()), Entrada::Ignorada, "caso: {c}");
        }
    }

    #[test]
    fn quita_el_retorno_de_carro_final() {
        let p = pet("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\r");
        assert_eq!(p.metodo, "ping");
    }

    #[test]
    fn metadatos_de_progreso_validos() {
        let p = pet(
            r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":{"_meta":{"progressToken":"t","otra":1}}}"#,
        );
        assert!(p.params.is_some());
    }

    #[test]
    fn orden_de_claves_de_las_respuestas() {
        let id = Valor::Numero(3.0);
        assert_eq!(
            json::escribir(&respuesta(&id, objeto([]))).unwrap(),
            r#"{"result":{},"jsonrpc":"2.0","id":3}"#
        );
        assert_eq!(
            json::escribir(&respuesta_error(
                &id,
                METODO_NO_ENCONTRADO,
                "Method not found"
            ))
            .unwrap(),
            r#"{"jsonrpc":"2.0","id":3,"error":{"code":-32601,"message":"Method not found"}}"#
        );
        assert_eq!(
            json::escribir(&notificacion("notifications/tools/list_changed")).unwrap(),
            r#"{"method":"notifications/tools/list_changed","jsonrpc":"2.0"}"#
        );
    }
}
