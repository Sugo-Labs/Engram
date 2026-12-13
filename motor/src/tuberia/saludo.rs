//! Saludo de autenticación MUTUA de la tubería (contrato `docs/daemon-ipc.md` §3):
//! porte de `src/daemon/handshake.js` y de la parte de mensajes de
//! `cliente.js`/`servidor.js`.
//!
//! Esquema: el servidor saluda primero con un `nonce_s` fresco; el cliente responde
//! `auth` con su `nonce_c` y la prueba `proof_c`, el HMAC-SHA256 del texto
//! `engram-client|nonce_s|nonce_c` con el token como clave; el servidor devuelve
//! `proof_s`, igual con el prefijo `engram-server|`.
//! El token NUNCA viaja: es solo la clave del HMAC, y la clave es el texto
//! hexadecimal del token tal cual (no sus bytes decodificados), como en Node.
//!
//! Por qué mutua (causa raíz de la revisión de seguridad de Node): con el esquema
//! antiguo un proceso que ocupara el nombre de la tubería (derivable) cosechaba el
//! token y el corpus. Ahora el cliente verifica `proof_s` ANTES de enviar nada, y un
//! impostor que no conoce el token no puede producirla. Los dos prefijos distintos
//! impiden reflejar una prueba como si fuera la del otro lado.
//!
//! Escrito para que el servidor (etapa 4) lo reutilice: las pruebas, el comparador
//! y los constructores de mensajes son comunes y no dependen del transporte.
//!
//! Puerta pública: [`PROTO_MAX`], [`nuevo_nonce`], [`prueba_cliente`],
//! [`prueba_servidor`], [`pruebas_iguales`], [`mensaje_server_hello`],
//! [`mensaje_auth`], [`interpretar_server_hello`], [`verificar_resultado_auth`].

use crate::cifra::{bytes_aleatorios, comparar_tiempo_constante, hex_codificar, hmac_sha256};
use crate::error::ErrorTuberia;
use crate::json::{objeto, Valor};

/// Versión del contrato que este cliente entiende; un demonio con `proto` mayor se rechaza (§3.7).
pub const PROTO_MAX: u64 = 1;

/// Tope de lectura de `daemon.token` (único dueño, lo comparten el demonio y los clientes): el
/// testigo real son 64 caracteres; lo leído de disco es entrada no fiable y un fichero ajeno con
/// ese nombre no debe cargarse entero en cada intento de conexión.
pub const TOPE_TESTIGO: u64 = 4096;

/// Nonce fresco de 32 bytes en hexadecimal (64 caracteres), anti-repetición: uno
/// por conexión en el servidor y otro por saludo en el cliente.
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si el sistema no da bytes aleatorios. Un nonce predecible anularía la
/// protección, así que no hay alternativa degradada.
pub fn nuevo_nonce() -> Result<String, ErrorTuberia> {
    bytes_aleatorios(32)
        .map(|b| hex_codificar(&b))
        .map_err(|e| ErrorTuberia::Internal(format!("no hay aleatorio para el nonce: {e}")))
}

fn prueba(prefijo: &str, token: &str, nonce_s: &str, nonce_c: &str) -> String {
    let mensaje = format!("{prefijo}|{nonce_s}|{nonce_c}");
    hex_codificar(&hmac_sha256(token.as_bytes(), mensaje.as_bytes()))
}

/// `proof_c` del cliente (§3.3): demuestra conocer el token sin enviarlo.
pub fn prueba_cliente(token: &str, nonce_s: &str, nonce_c: &str) -> String {
    prueba("engram-client", token, nonce_s, nonce_c)
}

/// `proof_s` del servidor (§3.4): demuestra que quien responde conoce el token.
pub fn prueba_servidor(token: &str, nonce_s: &str, nonce_c: &str) -> String {
    prueba("engram-server", token, nonce_s, nonce_c)
}

/// Compara dos pruebas en tiempo constante (§3.4/§3.5): un `==` cortaría en el
/// primer byte distinto y filtraría por tiempo cuántos coinciden.
pub fn pruebas_iguales(a: &str, b: &str) -> bool {
    comparar_tiempo_constante(a.as_bytes(), b.as_bytes())
}

/// Mensaje `server_hello` (§3.2), el primero que envía el servidor.
pub fn mensaje_server_hello(nonce_s: &str, version: &str, proto: u64) -> Valor {
    objeto([
        ("id", Valor::Numero(0.0)),
        ("method", Valor::Texto("server_hello".to_string())),
        (
            "params",
            objeto([
                ("nonce_s", Valor::Texto(nonce_s.to_string())),
                ("version", Valor::Texto(version.to_string())),
                ("proto", Valor::Numero(proto as f64)),
            ]),
        ),
    ])
}

/// Mensaje `auth` del cliente (§3.3). El orden de las claves es el de Node.
pub fn mensaje_auth(nonce_c: &str, cliente: &str, pid: u32, proof_c: &str) -> Valor {
    objeto([
        ("id", Valor::Numero(0.0)),
        ("method", Valor::Texto("auth".to_string())),
        (
            "params",
            objeto([
                ("nonce_c", Valor::Texto(nonce_c.to_string())),
                ("client", Valor::Texto(cliente.to_string())),
                ("pid", Valor::Numero(f64::from(pid))),
                ("proof_c", Valor::Texto(proof_c.to_string())),
            ]),
        ),
    ])
}

/// Lo que el cliente conserva del `server_hello`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaludoServidor {
    /// Reto del servidor.
    pub nonce_s: String,
    /// Versión del demonio (informativa).
    pub version: Option<String>,
    /// `proto` declarado, si lo declaró como número.
    pub proto: Option<u64>,
}

/// Valida el `server_hello` y la compatibilidad de `proto`.
///
/// # Errors
///
/// [`ErrorTuberia::Unauthorized`] si no es un `server_hello` con `nonce_s` de texto (otro extremo
/// hablando otra cosa); [`ErrorTuberia::ProtoIncompatible`] si el `proto` supera [`PROTO_MAX`]: se
/// decide con el hello, antes de responder nada (§3.7).
pub fn interpretar_server_hello(msg: &Valor) -> Result<SaludoServidor, ErrorTuberia> {
    let params = msg.campo("params");
    let nonce_s = params
        .and_then(|p| p.campo("nonce_s"))
        .and_then(Valor::como_texto);
    let es_hello = msg.campo("method").and_then(Valor::como_texto) == Some("server_hello");
    let nonce_s = match (es_hello, nonce_s) {
        (true, Some(n)) => n.to_string(),
        _ => {
            return Err(ErrorTuberia::Unauthorized(
                "el daemon no envió un server_hello válido".to_string(),
            ))
        }
    };
    let proto = params
        .and_then(|p| p.campo("proto"))
        .and_then(Valor::como_numero);
    if let Some(p) = proto {
        if p > PROTO_MAX as f64 {
            return Err(ErrorTuberia::ProtoIncompatible(format!(
                "daemon con proto {} > cliente {PROTO_MAX}: actualiza/reinicia el daemon",
                crate::json::numero_a_texto(p)
            )));
        }
    }
    Ok(SaludoServidor {
        nonce_s,
        version: params
            .and_then(|p| p.campo("version"))
            .and_then(Valor::como_texto)
            .map(str::to_string),
        proto: proto.filter(|p| *p >= 0.0).map(|p| p as u64),
    })
}

/// Verifica la respuesta al `auth` (§3.4-§3.5): ni error, ni `ok` distinto de
/// `true`, ni `proof_s` que no cuadre. La última comprobación es la que desenmascara
/// a un impostor: si no prueba conocer el token se aborta SIN haber enviado nunca
/// una petición.
///
/// # Errors
///
/// El del propio `error` de la respuesta (por código), o [`ErrorTuberia::Unauthorized`] si `ok` no
/// es `true` o `proof_s` no cuadra.
pub fn verificar_resultado_auth(
    msg: &Valor,
    token: &str,
    nonce_s: &str,
    nonce_c: &str,
) -> Result<(), ErrorTuberia> {
    if let Some(e) = msg.campo("error").filter(|e| !e.es_nulo()) {
        let codigo = e
            .campo("code")
            .and_then(Valor::como_texto)
            .filter(|c| !c.is_empty())
            .unwrap_or("unauthorized");
        let mensaje = e
            .campo("message")
            .and_then(Valor::como_texto)
            .filter(|m| !m.is_empty())
            .unwrap_or("el daemon rechazó el handshake");
        return Err(ErrorTuberia::desde_codigo(codigo, mensaje));
    }
    let resultado = msg.campo("result");
    let ok = resultado
        .and_then(|r| r.campo("ok"))
        .and_then(Valor::como_booleano)
        == Some(true);
    if !ok {
        return Err(ErrorTuberia::Unauthorized(
            "el daemon rechazó el handshake".to_string(),
        ));
    }
    let recibida = resultado
        .and_then(|r| r.campo("proof_s"))
        .and_then(Valor::como_texto)
        .unwrap_or("");
    if !pruebas_iguales(recibida, &prueba_servidor(token, nonce_s, nonce_c)) {
        return Err(ErrorTuberia::Unauthorized(
            "proof_s inválido: el daemon no prueba conocer el token (posible impostor/MITM) — abortando sin enviar nada"
                .to_string(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json;

    // Vectores calculados con node:crypto (createHmac('sha256', token)...) y fijados
    // aquí; la prueba diferencial `tests/tuberia_saludo.rs` los recalcula contra el
    // código real del repo con entradas aleatorias.
    const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const NS: &str = "aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11";
    const NC: &str = "bb22bb22bb22bb22bb22bb22bb22bb22bb22bb22bb22bb22bb22bb22bb22bb22";

    #[test]
    fn pruebas_con_prefijos_distintos() {
        let c = prueba_cliente(TOKEN, NS, NC);
        let s = prueba_servidor(TOKEN, NS, NC);
        assert_eq!(c.len(), 64);
        assert_ne!(c, s, "no se puede reflejar proof_c como proof_s");
        assert_eq!(c, prueba_cliente(TOKEN, NS, NC));
        assert_ne!(
            c,
            prueba_cliente(TOKEN, NC, NS),
            "el orden de los nonces importa"
        );
        assert_ne!(c, prueba_cliente("otro", NS, NC));
    }

    #[test]
    fn nonce_de_64_hex_y_distintos() {
        let a = nuevo_nonce().unwrap();
        let b = nuevo_nonce().unwrap();
        assert_eq!(a.len(), 64);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn mensajes_con_el_orden_de_node() {
        let auth = json::escribir(&mensaje_auth("nc", "hook", 42, "pc")).unwrap();
        assert_eq!(
            auth,
            r#"{"id":0,"method":"auth","params":{"nonce_c":"nc","client":"hook","pid":42,"proof_c":"pc"}}"#
        );
        let hello = json::escribir(&mensaje_server_hello("ns", "4.22.0", 1)).unwrap();
        assert_eq!(
            hello,
            r#"{"id":0,"method":"server_hello","params":{"nonce_s":"ns","version":"4.22.0","proto":1}}"#
        );
    }

    #[test]
    fn hello_valido_y_proto_mayor() {
        let ok = interpretar_server_hello(&mensaje_server_hello("ns", "4.22.0", 1)).unwrap();
        assert_eq!(ok.nonce_s, "ns");
        assert_eq!(ok.proto, Some(1));
        assert_eq!(ok.version.as_deref(), Some("4.22.0"));
        let e = interpretar_server_hello(&mensaje_server_hello("ns", "9", 2)).unwrap_err();
        assert_eq!(e.codigo(), "proto_incompatible");
        let raro = json::leer(r#"{"id":0,"method":"otra","params":{"nonce_s":"x"}}"#).unwrap();
        assert_eq!(
            interpretar_server_hello(&raro).unwrap_err().codigo(),
            "unauthorized"
        );
        let sin_nonce =
            json::leer(r#"{"id":0,"method":"server_hello","params":{"nonce_s":5}}"#).unwrap();
        assert_eq!(
            interpretar_server_hello(&sin_nonce).unwrap_err().codigo(),
            "unauthorized"
        );
    }

    fn resultado(ok: &str, proof: &str) -> Valor {
        json::leer(&format!(
            r#"{{"id":0,"result":{{"ok":{ok},"proof_s":"{proof}"}}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn verificacion_del_resultado() {
        let buena = prueba_servidor(TOKEN, NS, NC);
        assert!(verificar_resultado_auth(&resultado("true", &buena), TOKEN, NS, NC).is_ok());
        // Impostor: ok:true con una prueba inventada.
        let e = verificar_resultado_auth(&resultado("true", &"0".repeat(64)), TOKEN, NS, NC)
            .unwrap_err();
        assert_eq!(e.codigo(), "unauthorized");
        assert!(e.mensaje().contains("impostor"));
        // Reflejo: devolver proof_c como proof_s tampoco vale.
        let reflejo = prueba_cliente(TOKEN, NS, NC);
        assert!(verificar_resultado_auth(&resultado("true", &reflejo), TOKEN, NS, NC).is_err());
        // ok distinto de true.
        assert!(verificar_resultado_auth(&resultado("false", &buena), TOKEN, NS, NC).is_err());
        // Error remoto: se respeta su código.
        let err = json::leer(r#"{"id":0,"error":{"code":"shutting_down","message":"cerrando"}}"#)
            .unwrap();
        let e = verificar_resultado_auth(&err, TOKEN, NS, NC).unwrap_err();
        assert_eq!(e.codigo(), "shutting_down");
        // Error sin código: unauthorized por defecto.
        let err = json::leer(r#"{"id":0,"error":{}}"#).unwrap();
        assert_eq!(
            verificar_resultado_auth(&err, TOKEN, NS, NC)
                .unwrap_err()
                .codigo(),
            "unauthorized"
        );
    }
}
