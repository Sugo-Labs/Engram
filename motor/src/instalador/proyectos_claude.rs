//! Los proyectos que conoce Claude Code (`projects` de `~/.claude.json`), solo para LEER.
//!
//! Por qué: la 4.x escribía sus hooks y su `.mcp.json` en la carpeta desde la que se instaló, y
//! Claude Code guarda además servidores de ámbito «local» por proyecto. Tras un traslado, mirar
//! solo la carpeta actual dejaba sin ver los proyectos donde un cliente sigue arrancando la 4.x.
//! No se recorre el disco: la lista la da Claude Code, y de ella solo cuentan las carpetas que
//! existen. `~/.claude.json` es estado propio de Claude Code y NUNCA se escribe; se lee con el
//! único lector del instalador ([`super::mcp::leer_claude_json`]).
//!
//! Puerta pública (del instalador): [`ProyectosClaude`], [`leer`], [`de_json`].

use super::estilo_ruta::norm_path;
use super::mcp::leer_claude_json;
use crate::compat_js::es_verdadero_js;
use crate::json::Valor;
use crate::tuberia::Plataforma;
use std::collections::HashSet;
use std::path::Path;

/// Lo que Claude Code sabe de los proyectos del usuario.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct ProyectosClaude {
    /// Carpetas de proyecto que existen en disco, sin repetir y en el orden del fichero.
    pub carpetas: Vec<String>,
    /// Servidores MCP de ámbito local (`projects.<carpeta>.mcpServers`) de esas carpetas.
    pub locales: Vec<(String, Valor)>,
}

/// Lee los proyectos de `~/.claude.json`. Sin fichero, sin `projects` o ilegible, ninguno: quien
/// lo usa (la desinstalación) ya avisa aparte de un `~/.claude.json` ilegible.
pub(super) fn leer(plataforma: Plataforma, home: &str) -> ProyectosClaude {
    leer_claude_json(plataforma, home)
        .ok()
        .flatten()
        .as_ref()
        .map(de_json)
        .unwrap_or_default()
}

/// Los proyectos de un `~/.claude.json` ya leído (con [`super::mcp::leer_claude_json`], su único
/// lector): quien ya lo tiene no lo vuelve a leer, porque puede pesar varios MB.
pub(super) fn de_json(json: &Valor) -> ProyectosClaude {
    let mut leidos = ProyectosClaude::default();
    let Some(proyectos) = json.campo("projects").and_then(Valor::como_objeto) else {
        return leidos;
    };
    let mut vistas = HashSet::new();
    for (carpeta, datos) in proyectos.iter() {
        // Una carpeta que ya no existe no tiene nada que arrancar; una repetida con otra grafía
        // (Claude Code guarda `C:/x` y `C:\x` como claves distintas) cuenta una vez.
        if !Path::new(carpeta).is_dir() || !vistas.insert(norm_path(carpeta)) {
            continue;
        }
        leidos.carpetas.push(carpeta.to_string());
        if let Some(s) = datos.campo("mcpServers").filter(|s| es_verdadero_js(s)) {
            leidos.locales.push((carpeta.to_string(), s.clone()));
        }
    }
    leidos
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn solo_cuentan_las_carpetas_que_existen_y_cada_una_una_vez() {
        let d = std::env::temp_dir().join(format!("engram-proyectos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p1 = d.join("p1");
        std::fs::create_dir_all(&p1).unwrap();
        assert_eq!(
            de_json(&crate::json::leer("{}").unwrap()),
            ProyectosClaude::default()
        );
        let p1s = p1.to_string_lossy().replace('\\', "/");
        let fantasma = d.join("no-existe").to_string_lossy().replace('\\', "/");
        let json = crate::json::leer(&format!(
            r#"{{"projects":{{"{p1s}":{{"mcpServers":{{"engram":{{"command":"node"}}}}}},"{fantasma}":{{}},"{p1s}/":{{}}}}}}"#
        ))
        .unwrap();
        let l = de_json(&json);
        assert_eq!(l.carpetas, std::slice::from_ref(&p1s));
        assert_eq!(l.locales.len(), 1);
        assert_eq!(l.locales[0].0, p1s);
        let _ = std::fs::remove_dir_all(&d);
    }
}
