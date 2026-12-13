//! Respuesta de una herramienta y su forma MCP (`textResponse`, `jsonResponse` y `errorResponse` de
//! `engram-app.js`).
//!
//! Por qué un tipo y no el `Valor` MCP directamente: la herramienta dice QUÉ responde (un texto, un
//! objeto o un error) y la forma del protocolo tiene un solo dueño ([`Respuesta::a_mcp`]); el JSON
//! de un objeto sale con la sangría de dos espacios de `JSON.stringify(obj, null, 2)`.
//!
//! Puerta pública: [`Respuesta`].

use crate::json::{escribir_sangrado, objeto, Valor};

/// Lo que devuelve una herramienta.
#[derive(Debug, Clone, PartialEq)]
pub enum Respuesta {
    /// Texto para el agente (`textResponse`).
    Texto(String),
    /// Objeto que viaja como JSON sangrado (`jsonResponse`).
    Json(Valor),
    /// Error de la herramienta: viaja DENTRO del resultado con `isError: true` (`errorResponse`),
    /// nunca como error del protocolo.
    Error(String),
}

impl Respuesta {
    /// `{content: [{type: 'text', text}]}`, con `isError: true` si es un error.
    ///
    /// Un objeto que no se puede serializar (más anidado que el tope del escritor, cosa que ninguna
    /// herramienta construye) se convierte en un error legible en vez de en un pánico.
    pub fn a_mcp(&self) -> Valor {
        match self {
            Respuesta::Texto(t) => forma_mcp(t.clone(), false),
            Respuesta::Error(t) => forma_mcp(t.clone(), true),
            Respuesta::Json(v) => match escribir_sangrado(v) {
                Ok(t) => forma_mcp(t, false),
                Err(e) => forma_mcp(format!("no se pudo serializar la respuesta: {e}"), true),
            },
        }
    }

    /// ¿Es un error de la herramienta?
    pub fn es_error(&self) -> bool {
        matches!(self, Respuesta::Error(_))
    }
}

/// La forma del protocolo; también la usan las herramientas del demonio que no pasan por este
/// marco (`get_adn`), para que no haya dos.
pub fn forma_mcp(texto: String, error: bool) -> Valor {
    let contenido = Valor::Lista(vec![objeto([
        ("type", Valor::Texto("text".to_string())),
        ("text", Valor::Texto(texto)),
    ])]);
    if error {
        objeto([("content", contenido), ("isError", Valor::Booleano(true))])
    } else {
        objeto([("content", contenido)])
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::escribir;

    #[test]
    fn las_tres_formas() {
        let t = escribir(&Respuesta::Texto("hola".into()).a_mcp()).unwrap();
        assert_eq!(t, r#"{"content":[{"type":"text","text":"hola"}]}"#);
        let e = escribir(&Respuesta::Error("mal".into()).a_mcp()).unwrap();
        assert_eq!(
            e,
            r#"{"content":[{"type":"text","text":"mal"}],"isError":true}"#
        );
        let j = Respuesta::Json(objeto([
            ("a", Valor::Numero(1.0)),
            ("b", Valor::Lista(vec![])),
        ]));
        assert_eq!(
            escribir(&j.a_mcp()).unwrap(),
            r#"{"content":[{"type":"text","text":"{\n  \"a\": 1,\n  \"b\": []\n}"}]}"#
        );
    }
}
