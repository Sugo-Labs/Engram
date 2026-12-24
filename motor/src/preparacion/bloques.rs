//! Paso 6 de `engram preparar`: los bloques de configuración del cliente para pegar a mano
//! (`mcpServers` y `hooks`) con las rutas ya resueltas.
//!
//! Dueños: el servidor, de [`crate::instalador::ordenes_propias::servidor_mcp`]; los hooks, de
//! [`hooks_claude_code`] (la MISMA fuente que el instalador: este bloque era en Node una copia a
//! mano que se desactualizó); el JSON, de [`crate::json`]. Los hooks salen SIN el toque en el
//! hombro: el oído exige `asyncRewake` y una versión de Claude Code verificada, y esa puerta solo
//! la decide el instalador; quien pega a mano no la tiene.

use crate::adn::Adn;
use crate::instalador::entorno::Entorno;
use crate::instalador::hooks_claude::{hooks_claude_code, DefinicionHook};
use crate::instalador::orden_en_path::orden;
use crate::instalador::ordenes_propias::{servidor_mcp, CLAVE_SERVIDOR_MCP};
use crate::json::{escribir_sangrado, Objeto, Valor};
use std::path::Path;

/// Barras normales: válidas en JSON en los tres sistemas.
fn con_barras(t: &str) -> String {
    t.replace('\\', "/")
}

/// `JSON.stringify(v, null, 2)` con cada línea sangrada cuatro espacios.
fn sangrado(v: &Valor) -> Result<String, String> {
    let texto = escribir_sangrado(v).map_err(|e| e.to_string())?;
    Ok(texto
        .split('\n')
        .map(|l| format!("    {l}"))
        .collect::<Vec<_>>()
        .join("\n"))
}

/// Bloque `mcpServers` (ya sangrado).
fn bloque_mcp(entorno: &Entorno) -> Result<String, String> {
    let (command, args) = servidor_mcp(entorno.plataforma, &entorno.bin());
    let mut s = Objeto::new();
    s.insertar("command", Valor::Texto(con_barras(&command)));
    s.insertar(
        "args",
        Valor::Lista(args.into_iter().map(Valor::Texto).collect()),
    );
    let mut raiz = Objeto::new();
    raiz.insertar(CLAVE_SERVIDOR_MCP, Valor::Objeto(s));
    sangrado(&Valor::Objeto(raiz))
}

/// Bloque `hooks` (ya sangrado).
fn bloque_hooks(entorno: &Entorno) -> Result<String, String> {
    let adn = Adn::de_raiz(Path::new(&entorno.raiz)).map_err(|e| e.to_string())?;
    let mut eventos = Objeto::new();
    for (evento, defs) in hooks_claude_code(entorno, &adn, false) {
        let grupos = defs
            .iter()
            .map(|d| {
                // Este bloque se copia a mano a un JSON: barras normales también en Windows.
                let con_barras = DefinicionHook {
                    orden: con_barras(&d.orden),
                    ..d.clone()
                };
                let mut g = Objeto::new();
                if let Some(m) = d.matcher.as_deref().filter(|m| !m.is_empty()) {
                    g.insertar("matcher", Valor::Texto(m.to_string()));
                }
                g.insertar("hooks", Valor::Lista(vec![con_barras.valor_de_hook()]));
                Valor::Objeto(g)
            })
            .collect();
        eventos.insertar(evento, Valor::Lista(grupos));
    }
    sangrado(&Valor::Objeto(eventos))
}

/// El texto completo del paso 6 (sin la cabecera `[6/7]` ni las barras, que pone el orquestador).
///
/// # Errors
/// El texto del fallo si el genoma no se puede cargar o el JSON no se puede escribir.
pub fn texto(entorno: &Entorno) -> Result<Vec<String>, String> {
    Ok(vec![
        "\n  ~/.claude.json  →  clave \"mcpServers\" (merge, conserva los demás servidores):".into(),
        bloque_mcp(entorno)?,
        "\n  ~/.claude/settings.json  →  clave \"hooks\" (merge, conserva los hooks existentes):".into(),
        bloque_hooks(entorno)?,
        format!(
            "\n  Atajo (Claude Code): en vez de pegar a mano, `{}` cablea MCP + hooks",
            orden(entorno, "instalar")
        ),
        "  de forma idempotente y valida la instalación al final (health).".into(),
        // Antigravity tiene hooks nativos y el instalador se los cablea: mandarlo aquí al carril
        // PULL era decirle a su usuario que no hay nada que cablear.
        format!(
            "\n  Antigravity: carril PUSH propio. `{}` cablea en",
            orden(entorno, "instalar --apply")
        ),
        "  ~/.gemini/config/hooks.json SessionStart, PreInvocation, PostToolUse y Stop.".into(),
        "\n  Clientes SIN inyección (Gemini-nativo, Cursor, Windsurf): carril PULL.".into(),
        "  Registra el MCP igual (bloque mcpServers) y deja que lean AGENTS.md (lo genera el instalador).".into(),
        "\n  permissions.allow → añade solo: mcp__engram__recall / remember / stats / health (y mark_useful, supersede, etc. si quieres).".into(),
        "  ⚠ NO arrastres entradas allow con rutas absolutas de la máquina origen.".into(),
    ])
}
