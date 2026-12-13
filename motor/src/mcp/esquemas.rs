//! Validación de los `params` de cada método MCP, con el texto de error del SDK.
//!
//! El servidor de Node valida cada petición con un esquema zod ANTES de llamar al
//! manejador, y si falla responde `-32603` con `error.message` igual al JSON de las
//! incidencias de zod (`JSON.stringify(issues, null, 2)`). Un cliente solo ve ese texto,
//! así que se reproduce para los fallos que pueden darse de verdad (tipo equivocado o
//! campo ausente, que son los únicos que el esquema admite en estos métodos): no se
//! porta zod entero, solo las comprobaciones de los seis métodos que atiende el servidor.
//!
//! Las incidencias salen en el orden de las claves del esquema del SDK, que también es
//! observable en el texto.
//!
//! Puerta pública: [`ErrorEsquema`], [`validar_inicializar`], [`validar_pagina`],
//! [`validar_llamada`], [`validar_prompt`], [`validar_cancelacion`], [`Llamada`],
//! [`PeticionPrompt`].

use crate::json::{self, Objeto, Valor};
use crate::mcp::mensaje::id_valido;

/// Una incidencia de tipo (`invalid_type` de zod): lo único que estos esquemas producen.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Incidencia {
    esperado: &'static str,
    camino: Vec<String>,
    recibido: &'static str,
}

/// Fallo de validación: una o varias incidencias.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorEsquema {
    incidencias: Vec<Incidencia>,
}

impl ErrorEsquema {
    /// El mensaje del SDK: las incidencias como `JSON.stringify(issues, null, 2)`.
    ///
    /// Se escribe a mano porque el escritor del motor es compacto (como `JSON.stringify`
    /// sin sangría) y este es el único sitio que necesita sangría de dos espacios.
    pub fn mensaje(&self) -> String {
        let mut s = String::from("[");
        for (i, inc) in self.incidencias.iter().enumerate() {
            s.push_str(if i == 0 { "\n  {\n" } else { ",\n  {\n" });
            s.push_str(&format!("    \"expected\": {},\n", texto(inc.esperado)));
            s.push_str("    \"code\": \"invalid_type\",\n");
            if inc.camino.is_empty() {
                s.push_str("    \"path\": [],\n");
            } else {
                s.push_str("    \"path\": [\n");
                for (j, seg) in inc.camino.iter().enumerate() {
                    s.push_str("      ");
                    s.push_str(&texto(seg));
                    s.push_str(if j + 1 < inc.camino.len() {
                        ",\n"
                    } else {
                        "\n"
                    });
                }
                s.push_str("    ],\n");
            }
            let mensaje = format!(
                "Invalid input: expected {}, received {}",
                inc.esperado, inc.recibido
            );
            s.push_str(&format!("    \"message\": {}\n  }}", texto(&mensaje)));
        }
        s.push_str("\n]");
        s
    }
}

/// Texto como literal JSON (con los escapes de `JSON.stringify`).
fn texto(t: &str) -> String {
    json::escribir(&Valor::Texto(t.to_string())).unwrap_or_default()
}

/// Nombre del tipo recibido como lo da zod (`getParsedType`).
fn recibido(v: Option<&Valor>) -> &'static str {
    match v {
        None => "undefined",
        Some(Valor::Nulo) => "null",
        Some(Valor::Booleano(_)) => "boolean",
        Some(Valor::Numero(_)) => "number",
        Some(Valor::Texto(_)) => "string",
        Some(Valor::Lista(_)) => "array",
        Some(Valor::Objeto(_)) => "object",
    }
}

/// Acumulador de incidencias con el camino actual.
struct Validador {
    incidencias: Vec<Incidencia>,
}

impl Validador {
    fn nuevo() -> Self {
        Self {
            incidencias: Vec::new(),
        }
    }

    fn anotar(&mut self, esperado: &'static str, camino: &[&str], v: Option<&Valor>) {
        self.incidencias.push(Incidencia {
            esperado,
            camino: camino.iter().map(|s| s.to_string()).collect(),
            recibido: recibido(v),
        });
    }

    /// `params` obligatorio y objeto. Devuelve el objeto, o anota y devuelve `None`.
    fn params_objeto<'a>(&mut self, params: Option<&'a Valor>) -> Option<&'a Objeto> {
        match params {
            Some(Valor::Objeto(o)) => Some(o),
            otro => {
                self.anotar("object", &["params"], otro);
                None
            }
        }
    }

    /// Campo de texto obligatorio.
    fn texto_obligatorio(&mut self, o: &Objeto, campo: &str, camino: &[&str]) {
        if !matches!(o.obtener(campo), Some(Valor::Texto(_))) {
            self.anotar("string", camino, o.obtener(campo));
        }
    }

    /// Campo de texto opcional: ausente vale, `null` no (zod distingue `undefined` de `null`).
    fn texto_opcional(&mut self, o: &Objeto, campo: &str, camino: &[&str]) {
        if let Some(v) = o.obtener(campo) {
            if !matches!(v, Valor::Texto(_)) {
                self.anotar("string", camino, Some(v));
            }
        }
    }

    fn resultado<T>(self, valor: T) -> Result<T, ErrorEsquema> {
        if self.incidencias.is_empty() {
            Ok(valor)
        } else {
            Err(ErrorEsquema {
                incidencias: self.incidencias,
            })
        }
    }
}

/// `initialize`: `protocolVersion` texto, `capabilities` objeto, `clientInfo` con `name` y
/// `version` de texto (y `title`, `websiteUrl`, `description` de texto si están).
///
/// Devuelve la versión pedida. Las capacidades se aceptan como objeto sin mirar dentro:
/// el servidor no las usa y un cliente que las declare mal es rarísimo.
///
/// # Errors
///
/// [`ErrorEsquema`] si falta `protocolVersion`, `capabilities` o `clientInfo`, o alguno tiene un
/// tipo distinto del indicado.
pub fn validar_inicializar(params: Option<&Valor>) -> Result<String, ErrorEsquema> {
    let mut v = Validador::nuevo();
    let Some(p) = v.params_objeto(params) else {
        return v.resultado(String::new());
    };
    v.texto_obligatorio(p, "protocolVersion", &["params", "protocolVersion"]);
    if !matches!(p.obtener("capabilities"), Some(Valor::Objeto(_))) {
        v.anotar(
            "object",
            &["params", "capabilities"],
            p.obtener("capabilities"),
        );
    }
    match p.obtener("clientInfo") {
        Some(Valor::Objeto(c)) => {
            v.texto_obligatorio(c, "name", &["params", "clientInfo", "name"]);
            v.texto_opcional(c, "title", &["params", "clientInfo", "title"]);
            v.texto_obligatorio(c, "version", &["params", "clientInfo", "version"]);
            v.texto_opcional(c, "websiteUrl", &["params", "clientInfo", "websiteUrl"]);
            v.texto_opcional(c, "description", &["params", "clientInfo", "description"]);
        }
        otro => v.anotar("object", &["params", "clientInfo"], otro),
    }
    let version = p
        .obtener("protocolVersion")
        .and_then(Valor::como_texto)
        .unwrap_or_default()
        .to_string();
    v.resultado(version)
}

/// `tools/list` y `prompts/list`: `params` opcional con `cursor` de texto si está.
///
/// # Errors
///
/// [`ErrorEsquema`] si `params` no es un objeto o `cursor` no es texto.
pub fn validar_pagina(params: Option<&Valor>) -> Result<(), ErrorEsquema> {
    let mut v = Validador::nuevo();
    if let Some(Valor::Objeto(p)) = params {
        v.texto_opcional(p, "cursor", &["params", "cursor"]);
    }
    v.resultado(())
}

/// Cierto si `params` pide ejecución como tarea: `task` es un objeto con `ttl` numérico o
/// ausente. El SDK lo comprueba ANTES de validar el resto y, como el servidor no declara la
/// capacidad de tareas, rechaza la petición (ver [`MENSAJE_SIN_TAREAS`]).
pub fn pide_tarea(params: Option<&Valor>) -> bool {
    let Some(Valor::Objeto(p)) = params else {
        return false;
    };
    match p.obtener("task") {
        Some(Valor::Objeto(t)) => matches!(t.obtener("ttl"), None | Some(Valor::Numero(_))),
        _ => false,
    }
}

/// Mensaje con el que el SDK rechaza `tools/call` con `task` (`-32603`).
pub const MENSAJE_SIN_TAREAS: &str =
    "Server does not support task creation (required for tools/call)";

/// Parámetros ya validados de `tools/call`.
#[derive(Debug, Clone, PartialEq)]
pub struct Llamada {
    /// Nombre de la herramienta.
    pub nombre: String,
    /// Argumentos tal cual; `None` si no venían.
    pub argumentos: Option<Valor>,
}

/// `tools/call`: `params` objeto con `name` de texto y `arguments` (registro) opcional.
///
/// `task`, si viene, debe ser un objeto con `ttl` numérico opcional (esquema del SDK).
///
/// # Errors
///
/// [`ErrorEsquema`] si `params` no es un objeto, falta `name` o no es texto, `arguments` no es un
/// registro o `task` no cumple su esquema.
pub fn validar_llamada(params: Option<&Valor>) -> Result<Llamada, ErrorEsquema> {
    let mut v = Validador::nuevo();
    let Some(p) = v.params_objeto(params) else {
        return v.resultado(Llamada {
            nombre: String::new(),
            argumentos: None,
        });
    };
    match p.obtener("task") {
        None => {}
        Some(Valor::Objeto(t)) => {
            if let Some(ttl) = t.obtener("ttl") {
                if !matches!(ttl, Valor::Numero(_)) {
                    v.anotar("number", &["params", "task", "ttl"], Some(ttl));
                }
            }
        }
        otro => v.anotar("object", &["params", "task"], otro),
    }
    v.texto_obligatorio(p, "name", &["params", "name"]);
    let argumentos = match p.obtener("arguments") {
        None => None,
        Some(a @ Valor::Objeto(_)) => Some(a.clone()),
        otro => {
            v.anotar("record", &["params", "arguments"], otro);
            None
        }
    };
    let nombre = p
        .obtener("name")
        .and_then(Valor::como_texto)
        .unwrap_or_default()
        .to_string();
    v.resultado(Llamada { nombre, argumentos })
}

/// Parámetros ya validados de `prompts/get`.
#[derive(Debug, Clone, PartialEq)]
pub struct PeticionPrompt {
    /// Nombre del prompt.
    pub nombre: String,
    /// Argumento `tema`, si venía.
    pub tema: Option<String>,
}

/// `prompts/get`: `params` objeto con `name` de texto y `arguments` (registro de textos)
/// opcional.
///
/// # Errors
///
/// [`ErrorEsquema`] si `params` no es un objeto, falta `name` o no es texto, o `arguments` no es un
/// registro de textos.
pub fn validar_prompt(params: Option<&Valor>) -> Result<PeticionPrompt, ErrorEsquema> {
    let mut v = Validador::nuevo();
    let Some(p) = v.params_objeto(params) else {
        return v.resultado(PeticionPrompt {
            nombre: String::new(),
            tema: None,
        });
    };
    v.texto_obligatorio(p, "name", &["params", "name"]);
    let mut tema = None;
    match p.obtener("arguments") {
        None => {}
        Some(Valor::Objeto(a)) => {
            for (clave, valor) in a.iter() {
                match valor {
                    Valor::Texto(t) if clave == "tema" => tema = Some(t.clone()),
                    Valor::Texto(_) => {}
                    otro => v.anotar("string", &["params", "arguments", clave], Some(otro)),
                }
            }
        }
        otro => v.anotar("record", &["params", "arguments"], otro),
    }
    let nombre = p
        .obtener("name")
        .and_then(Valor::como_texto)
        .unwrap_or_default()
        .to_string();
    v.resultado(PeticionPrompt { nombre, tema })
}

/// `notifications/cancelled`: devuelve el `requestId` (texto o entero) si es válido.
///
/// Una cancelación mal formada el SDK la descarta sin más, así que aquí un `None` también
/// significa «ignorar».
pub fn validar_cancelacion(params: Option<&Valor>) -> Option<Valor> {
    let Some(Valor::Objeto(p)) = params else {
        return None;
    };
    // Mismo criterio que el id de la petición (texto o entero seguro): una sola regla en `mensaje`.
    p.obtener("requestId").filter(|id| id_valido(id)).cloned()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn v(t: &str) -> Valor {
        json::leer(t).unwrap()
    }

    #[test]
    fn mensaje_con_la_sangria_de_zod() {
        let e = validar_llamada(Some(&v(r#"{}"#))).unwrap_err();
        assert_eq!(
            e.mensaje(),
            "[\n  {\n    \"expected\": \"string\",\n    \"code\": \"invalid_type\",\n    \"path\": [\n      \"params\",\n      \"name\"\n    ],\n    \"message\": \"Invalid input: expected string, received undefined\"\n  }\n]"
        );
    }

    #[test]
    fn params_ausente_da_camino_de_un_segmento() {
        let e = validar_llamada(None).unwrap_err();
        assert!(e.mensaje().contains("\"path\": [\n      \"params\"\n    ]"));
        assert!(e.mensaje().contains("expected object, received undefined"));
    }

    #[test]
    fn varias_incidencias_en_el_orden_del_esquema() {
        let e = validar_inicializar(Some(&v("{}"))).unwrap_err();
        let m = e.mensaje();
        let a = m.find("protocolVersion").unwrap();
        let b = m.find("capabilities").unwrap();
        let c = m.find("clientInfo").unwrap();
        assert!(a < b && b < c);
        assert_eq!(m.matches("invalid_type").count(), 3);
    }

    #[test]
    fn inicializar_valido_devuelve_la_version() {
        let p = v(
            r#"{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"c","version":"1"}}"#,
        );
        assert_eq!(validar_inicializar(Some(&p)).unwrap(), "2025-06-18");
    }

    #[test]
    fn argumentos_de_llamada_deben_ser_registro() {
        let e = validar_llamada(Some(&v(r#"{"name":"x","arguments":[1]}"#))).unwrap_err();
        assert!(e.mensaje().contains("expected record, received array"));
        let e = validar_llamada(Some(&v(r#"{"name":"x","arguments":null}"#))).unwrap_err();
        assert!(e.mensaje().contains("expected record, received null"));
        let l = validar_llamada(Some(&v(r#"{"name":"x"}"#))).unwrap();
        assert_eq!(l.argumentos, None);
    }

    #[test]
    fn argumentos_de_prompt_deben_ser_textos() {
        let e = validar_prompt(Some(&v(r#"{"name":"x","arguments":{"tema":3}}"#))).unwrap_err();
        assert!(e.mensaje().contains("\"arguments\",\n      \"tema\""));
        let p = validar_prompt(Some(&v(r#"{"name":"x","arguments":{"tema":"t"}}"#))).unwrap();
        assert_eq!(p.tema.as_deref(), Some("t"));
    }

    #[test]
    fn paginas_aceptan_sin_params_y_rechazan_cursor_no_textual() {
        assert!(validar_pagina(None).is_ok());
        assert!(validar_pagina(Some(&v(r#"{"cursor":"a"}"#))).is_ok());
        assert!(validar_pagina(Some(&v(r#"{"cursor":1}"#))).is_err());
    }

    #[test]
    fn cancelacion_exige_id_valido() {
        assert!(validar_cancelacion(Some(&v(r#"{"requestId":3}"#))).is_some());
        assert!(validar_cancelacion(Some(&v(r#"{"requestId":"a"}"#))).is_some());
        assert!(validar_cancelacion(Some(&v(r#"{"requestId":1.5}"#))).is_none());
        assert!(validar_cancelacion(None).is_none());
    }
}
