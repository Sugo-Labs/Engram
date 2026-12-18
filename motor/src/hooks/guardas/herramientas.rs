//! Qué herramientas vigilan las guardas y cómo se saca la ruta de la entrada de cada una.
//!
//! Único dueño de la lista: el servidor de las guardas, el cableado del instalador (los matchers
//! de PreToolUse y PostToolUse) y `salud` (que comprueba que el matcher instalado los cubre) se la
//! piden a este módulo. Añadir una herramienta de escritura es una línea aquí.
//!
//! Qué herramientas de escritura de ficheros trae Claude Code (comprobado en 2.1.x): `Write`,
//! `Edit` y `NotebookEdit` (la ruta del cuaderno va en `notebook_path`, no en `file_path`).
//! `MultiEdit` figura en la spec y se vigila por si una versión del cliente la trae; si no existe,
//! su matcher no casa con nada y no cuesta nada.
//!
//! Puerta pública: [`Fase`], [`Clase`], [`clasificar`], [`vigiladas`], [`ruta_de`], [`Malformada`],
//! [`TOPE_DE_RUTA`], [`SET_PREFERENCE`] y [`GET_PREFERENCES`].

use crate::json::Valor;

/// Herramienta MCP con la que el modelo propone y confirma cambios en las preferencias.
pub const SET_PREFERENCE: &str = "mcp__engram__set_preference";
/// Herramienta MCP con la que el modelo carga una capa.
pub const GET_PREFERENCES: &str = "mcp__engram__get_preferences";

/// Herramientas de escritura de ficheros y campo de `tool_input` que lleva su ruta.
const ESCRITURA: [(&str, &str); 4] = [
    ("Write", "file_path"),
    ("Edit", "file_path"),
    ("MultiEdit", "file_path"),
    ("NotebookEdit", "notebook_path"),
];

/// Tope de una ruta que se acepta mirar, en bytes. Una ruta de Windows no pasa de 32 767
/// caracteres: más es una entrada hostil o rota, y no se le pasan los patrones (regla B.9, toda
/// entrada externa se acota antes de usarla).
pub const TOPE_DE_RUTA: usize = 32_768;

/// Momento del hook en el que se mira la herramienta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fase {
    /// `PreToolUse`: el freno y la guarda de turno.
    Antes,
    /// `PostToolUse`: marcar la capa cargada.
    Despues,
}

/// Qué papel tiene una herramienta vigilada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clase {
    /// Escribe un fichero; lleva el nombre del campo de `tool_input` con su ruta.
    Escritura(&'static str),
    /// Propone o confirma un cambio de preferencias.
    ProponeOConfirma,
    /// Carga una capa de preferencias.
    CargaCapa,
}

/// Por qué la entrada de una herramienta vigilada no se pudo leer. Es un fallo interno (la
/// herramienta pasa y se cuenta), no una denegación.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Malformada {
    /// Falta `tool_input` o no es un objeto.
    SinEntrada,
    /// Falta el campo de la ruta o no es texto.
    RutaNoEsTexto(&'static str),
    /// La ruta está vacía.
    RutaVacia,
    /// La ruta pasa de [`TOPE_DE_RUTA`].
    RutaDemasiadoLarga(usize),
    /// Falta un identificador del contexto (sesión, agente o turno) o no sirve.
    Contexto(&'static str),
}

impl std::fmt::Display for Malformada {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Malformada::SinEntrada => write!(f, "la herramienta no trae `tool_input`"),
            Malformada::RutaNoEsTexto(campo) => write!(f, "`tool_input.{campo}` no es texto"),
            Malformada::RutaVacia => write!(f, "la ruta está vacía"),
            Malformada::RutaDemasiadoLarga(n) => {
                write!(f, "la ruta mide {n} bytes y el tope es {TOPE_DE_RUTA}")
            }
            Malformada::Contexto(campo) => write!(f, "falta un `{campo}` utilizable"),
        }
    }
}

/// Papel de `herramienta` en `fase`, o `None` si las guardas no la vigilan ahí.
pub fn clasificar(fase: Fase, herramienta: &str) -> Option<Clase> {
    match fase {
        Fase::Antes => {
            if herramienta == SET_PREFERENCE {
                return Some(Clase::ProponeOConfirma);
            }
            ESCRITURA
                .iter()
                .find(|(nombre, _)| *nombre == herramienta)
                .map(|(_, campo)| Clase::Escritura(campo))
        }
        Fase::Despues => (herramienta == GET_PREFERENCES).then_some(Clase::CargaCapa),
    }
}

/// Nombres de las herramientas vigiladas en `fase`, en orden estable: de aquí salen los matchers que
/// cablea el instalador y lo que `salud` exige al matcher instalado.
pub fn vigiladas(fase: Fase) -> Vec<&'static str> {
    match fase {
        Fase::Antes => ESCRITURA
            .iter()
            .map(|(nombre, _)| *nombre)
            .chain(std::iter::once(SET_PREFERENCE))
            .collect(),
        Fase::Despues => vec![GET_PREFERENCES],
    }
}

/// Ruta que lleva `tool_input` en `campo`.
///
/// # Errors
///
/// [`Malformada`] si no hay entrada, el campo no es texto, está vacío o pasa de [`TOPE_DE_RUTA`].
pub fn ruta_de<'a>(
    campo: &'static str,
    tool_input: Option<&'a Valor>,
) -> Result<&'a str, Malformada> {
    let entrada = tool_input
        .filter(|v| v.como_objeto().is_some())
        .ok_or(Malformada::SinEntrada)?;
    let ruta = entrada
        .campo(campo)
        .and_then(Valor::como_texto)
        .ok_or(Malformada::RutaNoEsTexto(campo))?;
    if ruta.is_empty() {
        return Err(Malformada::RutaVacia);
    }
    if ruta.len() > TOPE_DE_RUTA {
        return Err(Malformada::RutaDemasiadoLarga(ruta.len()));
    }
    Ok(ruta)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    #[test]
    fn clasifica_por_fase() {
        assert_eq!(
            clasificar(Fase::Antes, "Write"),
            Some(Clase::Escritura("file_path"))
        );
        assert_eq!(
            clasificar(Fase::Antes, "NotebookEdit"),
            Some(Clase::Escritura("notebook_path"))
        );
        assert_eq!(
            clasificar(Fase::Antes, SET_PREFERENCE),
            Some(Clase::ProponeOConfirma)
        );
        assert_eq!(clasificar(Fase::Antes, "Read"), None);
        assert_eq!(clasificar(Fase::Antes, GET_PREFERENCES), None);
        assert_eq!(
            clasificar(Fase::Despues, GET_PREFERENCES),
            Some(Clase::CargaCapa)
        );
        assert_eq!(clasificar(Fase::Despues, "Write"), None);
    }

    #[test]
    fn la_lista_de_vigiladas_sale_de_la_misma_tabla() {
        assert_eq!(
            vigiladas(Fase::Antes),
            ["Write", "Edit", "MultiEdit", "NotebookEdit", SET_PREFERENCE]
        );
        assert_eq!(vigiladas(Fase::Despues), [GET_PREFERENCES]);
        for fase in [Fase::Antes, Fase::Despues] {
            for nombre in vigiladas(fase) {
                assert!(clasificar(fase, nombre).is_some(), "{nombre}");
            }
        }
    }

    #[test]
    fn la_ruta_se_valida_y_se_acota() {
        let v = |t: &str| leer(t).unwrap();
        let ok = v(r#"{"file_path":"C:\\a\\b.rs"}"#);
        assert_eq!(ruta_de("file_path", Some(&ok)), Ok("C:\\a\\b.rs"));
        assert_eq!(ruta_de("file_path", None), Err(Malformada::SinEntrada));
        assert_eq!(
            ruta_de("file_path", Some(&v("[1]"))),
            Err(Malformada::SinEntrada)
        );
        assert_eq!(
            ruta_de("file_path", Some(&v(r#"{"file_path":7}"#))),
            Err(Malformada::RutaNoEsTexto("file_path"))
        );
        assert_eq!(
            ruta_de("notebook_path", Some(&ok)),
            Err(Malformada::RutaNoEsTexto("notebook_path"))
        );
        assert_eq!(
            ruta_de("file_path", Some(&v(r#"{"file_path":""}"#))),
            Err(Malformada::RutaVacia)
        );
        let larga = Valor::Objeto(crate::json::Objeto::desde_pares(vec![(
            "file_path".into(),
            Valor::Texto("a".repeat(100_000)),
        )]));
        assert_eq!(
            ruta_de("file_path", Some(&larga)),
            Err(Malformada::RutaDemasiadoLarga(100_000))
        );
    }
}
