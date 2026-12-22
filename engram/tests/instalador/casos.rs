//! Matriz de estados iniciales del instalador, a mano y al azar con semilla fija.
//!
//! Cada estado es una máquina entera (ver [`Estado`]). Los contenidos usan marcas de ruta
//! (`{RAIZ_F}`, `{EXE_J}`...) que el banco expande, de modo que ningún estado lleva rutas de una
//! máquina y todos sirven tal cual como vectores.

use super::estado::{Estado, ExeBin};
use crate::comun::Azar;

/// Semillas de los estados al azar que se congelan como vectores y que recorre el diferencial.
pub const SEMILLAS_AZAR: [u64; 3] = [7, 1234, 987_654];

/// Nombre del grupo de vectores de las segundas pasadas (parten de lo que Rust dejó instalado).
pub const GRUPO_SEGUNDA_PASADA: &str = "segunda-pasada";

/// Nombre del grupo de vectores de los ficheros ilegibles.
pub const GRUPO_ILEGIBLES: &str = "ilegibles";

/// El estado de `nombre` dentro de un grupo de casos.
///
/// # Panics
/// Si no existe: un caso renombrado debe romper la prueba que lo cita, no desaparecer en silencio.
pub fn por_nombre(grupo: Vec<Estado>, nombre: &str) -> Estado {
    grupo
        .into_iter()
        .find(|e| e.nombre == nombre)
        .expect("no hay un caso con ese nombre")
}

/// Estados de los que parte la segunda pasada: instalaciones reales de cada cliente y de los casos
/// con más ajenos. Dueño único: el diferencial y el generador de vectores comparten la lista.
pub fn bases_segunda_pasada() -> Vec<Estado> {
    vec![
        por_nombre(clientes(), "claude-code"),
        por_nombre(clientes(), "claude-mas-antigravity"),
        por_nombre(skills(), "skills-crea-enlaces"),
        por_nombre(migracion(), "migra-con-ajenos-por-todas-partes"),
        por_nombre(env(), "env-migracion-miura"),
        por_nombre(limpios(), "limpia-apply"),
        por_nombre(limpios(), "limpia-agents-md"),
    ]
}

/// Todos los grupos de casos que se congelan como vectores, con el nombre de su fichero (sin las
/// segundas pasadas ni los ilegibles, que se generan a partir de lo que deja Rust).
pub fn grupos() -> Vec<(&'static str, Vec<Estado>)> {
    let al_azar: Vec<_> = SEMILLAS_AZAR
        .into_iter()
        .flat_map(|s| al_azar(s, 20))
        .collect();
    vec![
        ("limpios", limpios()),
        ("clientes", clientes()),
        ("toque", toque()),
        ("migracion", migracion()),
        ("mcp", mcp()),
        ("env", env()),
        ("generados", generados()),
        ("respaldos", respaldos()),
        ("skills", skills()),
        ("ejecutable", ejecutable()),
        ("interactivos", interactivos()),
        ("azar", al_azar),
    ]
}

/// Nombres de TODOS los grupos de vectores guardados, en el orden en que se comprueban. Salen de
/// [`grupos`] para que añadir un grupo no deje un vector sin comprobar sin que nadie lo note.
pub fn nombres_de_grupos() -> Vec<&'static str> {
    grupos()
        .into_iter()
        .map(|(n, _)| n)
        .chain([GRUPO_SEGUNDA_PASADA, GRUPO_ILEGIBLES])
        .collect()
}

/// `settings.json` de un usuario con cosas ajenas por todas partes: otro hook en un evento no
/// gestionado, otro en uno gestionado, un filtro propio en `PreToolUse`, permisos con el nombre
/// viejo de las herramientas, una línea de estado ajena y variables de entorno.
pub const SETTINGS_AJENO: &str = r#"{
  "model": "opus",
  "env": { "FOO": "1" },
  "hooks": {
    "Notification": [ { "hooks": [ { "type": "command", "command": "node \"/opt/otra-herramienta/bin/hook-otro.js\"", "timeout": 7 } ] } ],
    "Stop": [ { "hooks": [ { "type": "command", "command": "node \"/mis-scripts/notify.js\"", "timeout": 7 } ] } ],
    "PreToolUse": [ { "matcher": "Write|Edit", "hooks": [ { "type": "command", "command": "/usr/local/bin/guardia", "timeout": 3 } ] } ]
  },
  "permissions": { "allow": ["Bash(ls)", "mcp__miura-recall__recall", "mcp__miura-recall__remember", "mcp__engram__recall"], "deny": ["Bash(rm)"] },
  "statusLine": { "type": "command", "command": "node \"/mi/linea.js\"" }
}
"#;

/// Cuerpo de `hooks` con las órdenes VIEJAS de Node de los 12 hooks y la línea de estado nuestra.
/// `raiz` es la raíz tal como se escribe en la orden y `bin` el tramo hasta los guiones (con sus
/// separadores).
pub fn settings_con_ordenes_viejas(raiz: &str, bin: &str) -> String {
    let h = |guion: &str, timeout: u32, matcher: Option<&str>| {
        let m = matcher.map_or(String::new(), |m| format!(r#""matcher": "{m}", "#));
        format!(
            r#"[ {{ {m}"hooks": [ {{ "type": "command", "command": "node \"{raiz}{bin}{guion}\"", "timeout": {timeout} }} ] }} ]"#
        )
    };
    format!(
        r#"{{
  "model": "opus",
  "hooks": {{
    "SessionStart": {},
    "UserPromptSubmit": {},
    "PreToolUse": {},
    "PostToolUse": {},
    "PostToolUseFailure": {},
    "Stop": {},
    "SubagentStart": {},
    "SubagentStop": {},
    "SessionEnd": {},
    "PreCompact": {},
    "PostModelSwitch": {}
  }},
  "statusLine": {{ "type": "command", "command": "node \"{raiz}{bin}statusline-engram.js\"" }}
}}
"#,
        h("hook-session-start.js", 30, None),
        h("hook-user-prompt.js", 15, None),
        h("hook-pretooluse.js", 5, Some("Read|Grep")),
        h("hook-posttooluse.js", 5, Some("Read|WebFetch")),
        h("hook-posttoolusefailure.js", 5, None),
        h("hook-stop.js", 10, None),
        h("hook-subagent-start.js", 20, None),
        h("hook-subagent-stop.js", 10, None),
        h("hook-session-end.js", 10, None),
        h("hook-precompact.js", 10, None),
        h("hook-postmodelswitch.js", 10, None),
    )
}

/// Un cliente Claude Code instalado y detectado.
fn claude(e: Estado) -> Estado {
    e.con_env("CLAUDECODE", "1")
        .con_dir("home/.claude")
        .con_claude("2.1.400")
}

fn nuevo(n: &str) -> Estado {
    Estado::nuevo(n)
}

/// Máquinas limpias y variantes de modo de ejecución.
pub fn limpios() -> Vec<Estado> {
    vec![
        nuevo("limpia-apply"),
        nuevo("limpia-dry-run-yes").con_args(&["--dry-run", "--yes"]),
        nuevo("limpia-solo-yes").con_args(&["--yes"]),
        nuevo("limpia-dry-run-corto").con_args(&["-n", "-y"]),
        nuevo("limpia-apply-corto").con_args(&["-a"]),
        nuevo("limpia-apply-y-dry-run").con_args(&["--apply", "--dry-run"]),
        nuevo("limpia-opcion-desconocida").con_args(&["--apply", "--nada"]),
        nuevo("limpia-agents-md").con_args(&["--apply", "--agents-md"]),
        nuevo("limpia-con-exe-instalado").con_exe_bin(ExeBin::Igual),
        nuevo("dry-run-solo-sin-entrada").con_args(&["--dry-run"]),
        nuevo("sin-argumentos-sin-entrada").con_args(&[]),
        nuevo("limpia-en-la-raiz").con_cwd("raiz"),
        nuevo("claude-en-la-raiz")
            .con_cwd("raiz")
            .con_env("CLAUDECODE", "1")
            .con_dir("home/.claude")
            .con_claude("2.1.400"),
    ]
}

/// Cada cliente presente o ausente y sus combinaciones.
pub fn clientes() -> Vec<Estado> {
    let gemini_config = |e: Estado| e.con_dir("home/.gemini/config");
    vec![
        claude(nuevo("claude-code")),
        nuevo("claude-instalado-sin-entorno")
            .con_dir("home/.claude")
            .con_claude("2.1.400"),
        nuevo("claude-detectado-sin-directorio")
            .con_env("CLAUDECODE", "1")
            .con_claude("2.1.400"),
        nuevo("claude-entrypoint").con_env("CLAUDE_CODE_ENTRYPOINT", "cli").con_dir("home/.claude"),
        nuevo("claude-api-key").con_env("CLAUDE_CODE_API_KEY", "x").con_dir("home/.claude"),
        gemini_config(nuevo("antigravity-config")),
        nuevo("antigravity-solo-gemini").con_dir("home/.gemini"),
        nuevo("antigravity-agy-exe").con_texto("home/.gemini/bin/agy.exe", "x"),
        nuevo("antigravity-agy-sin-extension").con_texto("home/.gemini/bin/AGY", "x"),
        nuevo("antigravity-no-agy").con_texto("home/.gemini/bin/agyx.exe", "x"),
        nuevo("antigravity-extension-vscode").con_dir("home/.vscode/extensions/google.google-antigravity-1.2.3"),
        nuevo("antigravity-entorno").con_env("ANTIGRAVITY_TRAJECTORY_ID", "t1"),
        nuevo("antigravity-entorno-con-gemini").con_env("ANTIGRAVITY_X", "1").con_dir("home/.gemini"),
        nuevo("cursor-entorno").con_env("CURSOR_SESSION_ID", "s"),
        nuevo("cursor-carpeta").con_dir("ws/.cursor"),
        nuevo("vscode-hooks").con_texto("ws/.vscode/hooks.json", "{}"),
        nuevo("ollama").con_env("OLLAMA_HOST", "h:1"),
        nuevo("gemini-api-key-no-es-ide").con_env("GEMINI_API_KEY", "k"),
        // Combinaciones.
        claude(gemini_config(nuevo("claude-mas-antigravity"))),
        claude(gemini_config(nuevo("claude-mas-antigravity-agents-md"))).con_args(&["--apply", "--agents-md"]),
        claude(gemini_config(nuevo("claude-mas-antigravity-env-agents-md"))).con_env("ENGRAM_AGENTS_MD", "1"),
        claude(gemini_config(nuevo("claude-mas-antigravity-env-true"))).con_env("ENGRAM_AGENTS_MD", "true"),
        gemini_config(nuevo("cursor-mas-antigravity")).con_env("CURSOR_SESSION_ID", "s"),
        gemini_config(nuevo("vscode-mas-antigravity")).con_texto("ws/.vscode/hooks.json", "{}"),
        gemini_config(nuevo("antigravity-con-agents-md-con-bloque"))
            .con_texto("ws/AGENTS.md", "# Mío\n\ntexto\n\n<!-- SUGO-ENGRAM:START · generado por init-engram, no edites dentro de este bloque -->\nviejo\n<!-- SUGO-ENGRAM:END -->\n"),
        gemini_config(nuevo("antigravity-con-agents-md-solo-bloque"))
            .con_texto("ws/AGENTS.md", "<!-- SUGO-ENGRAM:START · generado por init-engram, no edites dentro de este bloque -->\nviejo\n<!-- SUGO-ENGRAM:END -->\n"),
        gemini_config(nuevo("antigravity-con-agents-md-bloque-con-espacios"))
            .con_texto("ws/AGENTS.md", "  \n\n<!-- SUGO-ENGRAM:START -->\nx\n<!-- SUGO-ENGRAM:END -->\n\n  \n"),
        gemini_config(nuevo("antigravity-con-agents-md-ajeno"))
            .con_texto("ws/AGENTS.md", "# Solo mío\n"),
        gemini_config(nuevo("antigravity-dry-run")).con_args(&["--dry-run", "--yes"]),
        nuevo("workspace-es-config-de-antigravity")
            .con_dir("home/.gemini/config")
            .con_cwd("home/.gemini/config")
            .con_texto("home/.gemini/config/AGENTS.md", "reglas a mano\n"),
        nuevo("workspace-es-config-con-agents-md-opt-in")
            .con_dir("home/.gemini/config")
            .con_cwd("home/.gemini/config")
            .con_args(&["--apply", "--agents-md"]),
        nuevo("gemini-md-existente-con-contenido")
            .con_texto("home/.gemini/GEMINI.md", "# Mis reglas\n\nalgo\n"),
        nuevo("gemini-md-con-variante-de-marcador")
            .con_texto("home/.gemini/GEMINI.md", "antes\n\n<!-- SUGO-ENGRAM:START · generado/parcheado para Antigravity -->\nviejo\n<!-- SUGO-ENGRAM:END -->\n\ndespués\n"),
        nuevo("antigravity-hooks-json-ajeno")
            .con_texto("home/.gemini/config/hooks.json", r#"{"plugin-del-usuario":{"PostToolUse":[{"matcher":"run_command","hooks":[{"type":"command","command":"./lint.sh"}]}]},"engram-bootloader":{"PostInvocation":[{"type":"command","command":"node /x/bin/hook-antigravity-post.js"}]}}"#),
    ]
}

/// La puerta del toque en el hombro (versión de Claude Code y `ENGRAM_WAKE`).
pub fn toque() -> Vec<Estado> {
    let base = |n: &str| nuevo(n).con_env("CLAUDECODE", "1").con_dir("home/.claude");
    vec![
        base("toque-version-exacta").con_claude("2.1.332"),
        base("toque-version-insuficiente").con_claude("2.1.331"),
        base("toque-version-mayor").con_claude("10.0.0"),
        base("toque-sin-version"),
        base("toque-apagado-por-entorno")
            .con_claude("2.1.400")
            .con_env("ENGRAM_WAKE", "0"),
        base("toque-apagado-false")
            .con_claude("2.1.400")
            .con_env("ENGRAM_WAKE", " FALSE "),
        base("toque-entorno-vacio-es-encendido")
            .con_claude("2.1.400")
            .con_env("ENGRAM_WAKE", ""),
        base("toque-entorno-uno")
            .con_claude("2.1.400")
            .con_env("ENGRAM_WAKE", "1"),
        base("toque-apagado-en-dotenv")
            .con_claude("2.1.400")
            .con_texto("raiz/.env", "ENGRAM_WAKE=0\n"),
        base("toque-apagado-en-dotenv-entre-comillas")
            .con_claude("2.1.400")
            // La clave va en mayúsculas: la verificación posterior lee el `.env` con el analizador de
            // `Config` (distingue mayúsculas) y Node, en Windows, con `process.env` (no las
            // distingue); una clave en minúsculas diverge ahí a propósito (D-254), no en el instalador.
            .con_texto("raiz/.env", "A=1\n  ENGRAM_WAKE = \"false\"  \nB=2\n"),
        base("toque-dotenv-comilla-suelta")
            .con_claude("2.1.400")
            .con_texto("raiz/.env", "ENGRAM_WAKE=0'\n"),
        base("toque-dotenv-valor-en-linea-siguiente")
            .con_claude("2.1.400")
            .con_texto("raiz/.env", "ENGRAM_WAKE=\n0\n"),
        base("toque-dotenv-comentado")
            .con_claude("2.1.400")
            .con_texto("raiz/.env", "# ENGRAM_WAKE=0\n"),
        base("toque-entorno-manda-sobre-dotenv")
            .con_claude("2.1.400")
            .con_env("ENGRAM_WAKE", "1")
            .con_texto("raiz/.env", "ENGRAM_WAKE=0\n"),
        base("toque-version-por-extension")
            .con_dir("home/.vscode/extensions/anthropic.claude-code-2.1.340-win32-x64")
            .con_dir("home/.vscode/extensions/anthropic.claude-code-2.1.99")
            .con_dir("home/.vscode/extensions/otra.extension-9.9.9"),
        base("toque-extension-vieja")
            .con_dir("home/.vscode/extensions/anthropic.claude-code-2.1.300"),
        base("toque-version-por-transcript")
            .con_texto(
                "home/.claude/projects/a/s1.jsonl",
                "{\"type\":\"user\",\"version\":\"2.1.100\"}\n",
            )
            .con_texto(
                "home/.claude/projects/b/s2.jsonl",
                "{\"type\":\"user\"}\n{\"type\":\"assistant\",\"version\":\"2.1.350\"}\n",
            ),
        base("toque-la-mayor-de-las-fuentes")
            .con_claude("2.1.320")
            .con_dir("home/.vscode/extensions/anthropic.claude-code-2.1.300")
            .con_texto(
                "home/.claude/projects/a/s.jsonl",
                "{\"version\":\"2.1.340\"}\n",
            ),
        base("toque-ya-cableado-y-ahora-apagado")
            .con_claude("2.1.400")
            .con_env("ENGRAM_WAKE", "0")
            .con_texto("home/.claude/settings.json", &toque_cableado_json()),
    ]
}

/// `settings.json` con el toque ya cableado (oído y límite) y un hook ajeno en cada evento.
fn toque_cableado_json() -> String {
    r#"{
  "hooks": {
    "Stop": [
      { "hooks": [ { "type": "command", "command": "node \"/mis-scripts/notify.js\"", "timeout": 7 } ] },
      { "hooks": [ { "type": "command", "command": "\"{EXE_J}\" hook stop", "timeout": 10 } ] },
      { "hooks": [ { "type": "command", "command": "\"{EXE_J}\" hook oido", "timeout": 10 } ] }
    ],
    "StopFailure": [
      { "matcher": "rate_limit", "hooks": [ { "type": "command", "command": "other-tool", "timeout": 7 } ] },
      { "matcher": "otro", "hooks": [ { "type": "command", "command": "\"{EXE_J}\" hook stopfailure", "timeout": 99 } ] }
    ]
  }
}
"#
    .to_string()
}

/// Migración desde las órdenes viejas de Node y entradas ajenas mezcladas.
pub fn migracion() -> Vec<Estado> {
    let viejas_f = settings_con_ordenes_viejas("{RAIZ_F}", "/bin/");
    let viejas_w = settings_con_ordenes_viejas("{RAIZ_J}", "\\\\bin\\\\");
    let mixto = r#"{
  "hooks": {
    "Stop": [ { "hooks": [
      { "type": "command", "command": "node \"/mis/notify.js\"", "timeout": 7 },
      { "type": "command", "command": "node \"{RAIZ_F}/bin/hook-stop.js\"", "timeout": 10 }
    ] } ],
    "SessionStart": [ { "hooks": [ { "type": "command", "command": "node \"C:\\otra\\raiz\\bin\\hook-session-start.js\"", "timeout": 30 } ] } ],
    "PreToolUse": [ { "matcher": "Write|Edit|Bash", "hooks": [ { "type": "command", "command": "node \"{RAIZ_F}/bin/hook-pretooluse.js\"", "timeout": 5 } ] } ]
  }
}
"#;
    vec![
        claude(nuevo("migra-ordenes-viejas-barras")).con_texto("home/.claude/settings.json", &viejas_f),
        claude(nuevo("migra-ordenes-viejas-nativas")).con_texto("home/.claude/settings.json", &viejas_w),
        claude(nuevo("migra-grupo-mixto-y-otra-raiz")).con_texto("home/.claude/settings.json", mixto),
        claude(nuevo("migra-con-ajenos-por-todas-partes")).con_texto("home/.claude/settings.json", SETTINGS_AJENO),
        claude(nuevo("migra-con-ajenos-y-mcp-viejo"))
            .con_texto("home/.claude/settings.json", SETTINGS_AJENO)
            .con_texto("ws/.mcp.json", r#"{"mcpServers":{"engram":{"command":"node","args":["{RAIZ_F}/src/server.js"],"env":{"ENGRAM_DEBUG":"1"}},"otro":{"command":"otro-servidor","args":["--x"]}}}"#),
        claude(nuevo("orden-nueva-de-otra-raiz")).con_texto(
            "home/.claude/settings.json",
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"\"C:\\otra\\raiz\\bin\\engram.exe\" hook stop","timeout":10}]}]},"statusLine":{"type":"command","command":"\"C:\\otra\\raiz\\bin\\engram.exe\" statusline"}}"#,
        ),
        claude(nuevo("hooks-duplicados-mayusculas")).con_texto(
            "home/.claude/settings.json",
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"node \"{RAIZ_F}/bin/hook-stop.js\"","timeout":10}]},{"hooks":[{"type":"command","command":"NODE \"{RAIZ_F}/BIN/HOOK-STOP.JS\"","timeout":10}]}]}}"#,
        ),
        claude(nuevo("hooks-eventos-vacios-y-ajenos")).con_texto(
            "home/.claude/settings.json",
            r#"{"hooks":{"Stop":[],"SessionEnd":"no-es-lista","Notification":[],"PostToolUse":[{"hooks":[]},{"matcher":"x"},"cadena"]}}"#,
        ),
        claude(nuevo("hooks-timeout-y-matcher-a-reconciliar")).con_texto(
            "home/.claude/settings.json",
            r#"{"hooks":{"PreToolUse":[{"matcher":"Write|Edit|Bash","hooks":[{"type":"command","command":"\"{EXE_J}\" hook pretooluse","timeout":99}]}],"Stop":[{"hooks":[{"type":"command","command":"\"{EXE_J}\" hook stop"}]}]}}"#,
        ),
        claude(nuevo("hooks-grupo-propio-con-matcher-de-mas")).con_texto(
            "home/.claude/settings.json",
            r#"{"hooks":{"Stop":[{"matcher":"x","hooks":[{"type":"command","command":"\"{EXE_J}\" hook stop","timeout":10}]}]}}"#,
        ),
        claude(nuevo("statusline-vieja-nuestra")).con_texto(
            "home/.claude/settings.json",
            r#"{"statusLine":{"type":"command","command":"node \"{RAIZ_F}/bin/statusline-engram.js\""}}"#,
        ),
        claude(nuevo("statusline-ajena")).con_texto(
            "home/.claude/settings.json",
            r#"{"statusLine":{"type":"command","command":"node \"/mi/linea.js\""}}"#,
        ),
        claude(nuevo("solo-statusline-a-migrar-sin-hooks-previos")).con_texto(
            "home/.claude/settings.json",
            r#"{"statusLine":{"command":"\"/otra/bin/engram\" statusline"}}"#,
        ),
        claude(nuevo("settings-vacio-objeto")).con_texto("home/.claude/settings.json", "{}"),
        claude(nuevo("settings-claves-numericas")).con_texto("home/.claude/settings.json", r#"{"b":1,"2":2,"a":{"10":1,"9":2}}"#),
        claude(nuevo("ambito-global-con-local"))
            .con_texto("ws/.claude/settings.local.json", r#"{"permissions":{"allow":["mcp__miura-recall__recall","mcp__miura-recall__recall"]},"x":1}"#)
            .con_texto("home/.claude/settings.json", SETTINGS_AJENO),
        claude(nuevo("permisos-sin-entradas-viejas")).con_texto("home/.claude/settings.json", r#"{"permissions":{"allow":["a","a","b"]}}"#),
        claude(nuevo("permisos-con-tipos-mezclados")).con_texto("home/.claude/settings.json", r#"{"permissions":{"allow":["mcp__miura-recall__a",5,null,{"x":1},"mcp__engram__a"],"ask":"no","deny":[]}}"#),
    ]
}

/// Registro del servidor MCP y `~/.claude.json`.
pub fn mcp() -> Vec<Estado> {
    let nuevo_mcp = r#"{"mcpServers":{"engram":{"command":"{EXE_J}","args":["mcp"],"env":{}}}}"#;
    vec![
        claude(nuevo("mcp-limpio")),
        claude(nuevo("mcp-nuevo-idempotente")).con_texto("ws/.mcp.json", nuevo_mcp),
        claude(nuevo("mcp-viejo-con-env")).con_texto("ws/.mcp.json", r#"{"mcpServers":{"engram":{"command":"node","args":["{RAIZ_F}/src/server.js"],"env":{"A":"b"}},"otro":{"command":"x"}}}"#),
        claude(nuevo("mcp-clave-miura-recall")).con_texto("ws/.mcp.json", r#"{"mcpServers":{"miura-recall":{"command":"node","args":["{RAIZ_F}/src/server.js"],"env":{"K":"v"}}}}"#),
        claude(nuevo("mcp-miura-y-engram-a-la-vez")).con_texto("ws/.mcp.json", r#"{"mcpServers":{"miura-recall":{"command":"x"},"engram":{"command":"{EXE_J}","args":["mcp"]}}}"#),
        claude(nuevo("mcp-entrada-ajena")).con_texto("ws/.mcp.json", r#"{"mcpServers":{"engram":{"command":"otro-programa","args":["--serve"]}}}"#),
        claude(nuevo("mcp-entrada-ajena-sin-command")).con_texto("ws/.mcp.json", r#"{"mcpServers":{"engram":{"url":"http://x"}}}"#),
        claude(nuevo("mcp-entrada-falsa-numero")).con_texto("ws/.mcp.json", r#"{"mcpServers":{"engram":5}}"#),
        claude(nuevo("mcp-entrada-null")).con_texto("ws/.mcp.json", r#"{"mcpServers":{"engram":null,"b":1}}"#),
        claude(nuevo("mcp-otra-raiz")).con_texto("ws/.mcp.json", r#"{"mcpServers":{"engram":{"command":"C:\\otra\\bin\\engram.exe","args":["mcp"],"env":{"Z":"1"}}}}"#),
        claude(nuevo("mcp-sin-clave-mcpservers")).con_texto("ws/.mcp.json", r#"{"otra":1}"#),
        claude(nuevo("mcp-servers-null")).con_texto("ws/.mcp.json", r#"{"mcpServers":null}"#),
        claude(nuevo("mcp-args-distintos")).con_texto("ws/.mcp.json", r#"{"mcpServers":{"engram":{"command":"{EXE_J}","args":["mcp","--x"]}}}"#),
        claude(nuevo("mcp-env-falsy")).con_texto("ws/.mcp.json", r#"{"mcpServers":{"engram":{"command":"node","args":["{RAIZ_F}/src/server.js"],"env":0}}}"#),
        // `~/.claude.json` de Claude Code.
        claude(nuevo("mcp-a-nivel-usuario-nuevo")).con_texto("home/.claude.json", r#"{"numStartups":3,"mcpServers":{"engram":{"command":"{EXE_J}","args":["mcp"]}}}"#),
        claude(nuevo("mcp-a-nivel-usuario-viejo")).con_texto("home/.claude.json", r#"{"mcpServers":{"engram":{"command":"node","args":["{RAIZ_F}/src/server.js"]}}}"#),
        claude(nuevo("mcp-a-nivel-usuario-con-residuo-en-proyecto"))
            .con_texto("home/.claude.json", r#"{"mcpServers":{"engram":{"command":"{EXE_J}","args":["mcp"]}}}"#)
            .con_texto("ws/.mcp.json", r#"{"mcpServers":{"miura-recall":{"command":"x"},"otro":{"command":"y"}}}"#),
        claude(nuevo("mcp-a-nivel-usuario-solo-miura")).con_texto("home/.claude.json", r#"{"mcpServers":{"miura-recall":{"command":"x"}}}"#),
        claude(nuevo("mcp-claude-json-sin-servidores")).con_texto("home/.claude.json", r#"{"numStartups":3}"#),
        claude(nuevo("mcp-claude-json-lista")).con_texto("home/.claude.json", "[1,2]"),
        claude(nuevo("mcp-a-nivel-usuario-sin-mcp-json")).con_texto("home/.claude.json", r#"{"mcpServers":{"engram":{"command":"x"}}}"#),
    ]
}

/// `.env` del servidor: siembra, fusión y migración.
pub fn env() -> Vec<Estado> {
    let e = |n: &str, contenido: &str| nuevo(n).con_texto("raiz/.env", contenido);
    vec![
        e("env-vacio", ""),
        e("env-solo-saltos", "\n\n"),
        e("env-valores-del-usuario", "ENGRAM_RERANKER=0\nENGRAM_AUTO_DEPTH=0\nMCP_MEMORY_DB=/x/y.db\n"),
        e("env-claves-comentadas", "# ENGRAM_RERANKER=1\n#ENGRAM_AUTO_DEPTH=1\n"),
        e("env-claves-desconocidas", "MI_VARIABLE=1\nOTRA=dos\n# comentario\n"),
        e("env-sin-salto-final", "A=1"),
        e("env-crlf", "A=1\r\nENGRAM_RERANKER=1\r\n"),
        e("env-crlf-con-migracion", "MIURA_RECALL_HOOK_LOG=/x\r\nA=1\r\n"),
        e("env-migracion-miura", "MIURA_RECALL_HOOK_LOG=C:\\x\\log\nMIURA_TELEMETRY_AUTOPUSH=1\nMIURA_DEVICE=cpu\nMIURA_EMBEDDING_MODEL=e5\nMCP_MEMORY_HOOK_THRESHOLD=0.45\nENGRAM_ORGANIC_THRESHOLDS=1\nGEMINI_API_KEY=secreto-intacto\n# un comentario suelto\n"),
        e("env-migracion-con-sangria", "  MIURA_X = 2\n\tMIURA_RECALL_Y=3\nMIURA_=4\nMIURA_RECALL_=5\n"),
        e("env-migrado-idempotente", "ENGRAM_HOOK_LOG=x\n# MIURA_DEVICE=cpu  # (obsoleta tras V2 qwen — ignorada; migración SLE)\n"),
        e("env-minusculas-y-espacios", "engram_reranker = 0\n  ENGRAM_AUTO_DEPTH =1\n"),
        e("env-completo", &env_completo()),
        e("env-completo-con-espacios-finales", &format!("{}\n\n   \n", env_completo())),
        e("env-no-utf8-claves", "A=1\n"),
        e("env-con-api-key-existente", "GEMINI_API_KEY=abc\n"),
        e("env-unicode", "NOMBRE=ñandú ✓\n# comentario ñ\n"),
        e("env-linea-con-separador-unicode", "A=1\u{2028}B=2\nMIURA_X=1\u{2028}\n"),
        nuevo("env-con-api-key-en-cliente-no-claude").con_env("CURSOR_SESSION_ID", "s"),
    ]
}

/// Un `.env` que ya trae todas las claves sembradas y una retirada que conserva una instalación
/// anterior.
fn env_completo() -> String {
    [
        "ENGRAM_ORGANIC_THRESHOLDS",
        "ENGRAM_EXPAND_SEMANTIC",
        "ENGRAM_AUTO_DEPTH",
        "ENGRAM_RERANKER",
        "ENGRAM_AUTO_SUPERSEDE",
        "ENGRAM_SESSION_HYGIENE",
        "ENGRAM_PREFS_MIRROR",
        "ENGRAM_UNLOAD_IDLE",
    ]
    .iter()
    .map(|k| format!("{k}=1\n"))
    .collect()
}

/// Ficheros generados editados a mano dentro y fuera de los marcadores.
pub fn generados() -> Vec<Estado> {
    let marcado = |interior: &str| {
        format!("<!-- SUGO-ENGRAM:START · generado por init-engram, no edites dentro de este bloque -->\n{interior}\n<!-- SUGO-ENGRAM:END -->")
    };
    vec![
        nuevo("claude-md-existente")
            .con_texto("ws/.claude/CLAUDE.md", "# Mi CLAUDE.md\n\nreglas mías\n"),
        claude(nuevo("claude-md-existente-claude"))
            .con_texto("ws/.claude/CLAUDE.md", "# Mi CLAUDE.md\n"),
        nuevo("claude-md-con-topics-en-pull").con_texto("ws/.claude/CLAUDE.md", ""),
        nuevo("agents-md-solo-usuario").con_texto("ws/AGENTS.md", "# Mío\n\ncontenido propio\n"),
        nuevo("agents-md-usuario-sin-salto-final").con_texto("ws/AGENTS.md", "mío sin salto"),
        nuevo("agents-md-bloque-editado-dentro").con_texto(
            "ws/AGENTS.md",
            &format!("antes\n\n{}\n\ndespués\n", marcado("editado a mano")),
        ),
        nuevo("agents-md-contenido-fuera-y-dentro").con_texto(
            "ws/AGENTS.md",
            &format!("{}\n\nmío al final\n", marcado("x")),
        ),
        nuevo("agents-md-marcador-legado").con_texto(
            "ws/AGENTS.md",
            "mío\n\n<!-- MIURA-RECALL:START -->\nviejo\n<!-- MIURA-RECALL:END -->\n\nmás\n",
        ),
        nuevo("agents-md-marcador-sin-cierre").con_texto(
            "ws/AGENTS.md",
            "mío\n<!-- SUGO-ENGRAM:START -->\nsin cierre\n",
        ),
        nuevo("agents-md-cierre-antes-de-apertura").con_texto(
            "ws/AGENTS.md",
            "<!-- SUGO-ENGRAM:END -->\n<!-- SUGO-ENGRAM:START -->\n",
        ),
        nuevo("agents-md-dos-bloques").con_texto(
            "ws/AGENTS.md",
            &format!("{}\n\nentre\n\n{}\n", marcado("a"), marcado("b")),
        ),
        nuevo("agents-md-crlf")
            .con_texto("ws/AGENTS.md", &format!("mío\r\n\r\n{}\r\n", marcado("c"))),
        nuevo("agents-md-solo-espacios").con_texto("ws/AGENTS.md", "   \n\n"),
        nuevo("agents-md-vacio").con_texto("ws/AGENTS.md", ""),
        nuevo("agents-md-ya-al-dia")
            .con_args(&["--apply"])
            .con_texto("ws/AGENTS.md", "viejo"),
        nuevo("agents-md-con-dolares").con_texto("ws/AGENTS.md", "coste $& $' $1 $$\n"),
        nuevo("agents-md-unicode").con_texto("ws/AGENTS.md", "# ñandú ✓ 🧠\n"),
        nuevo("sin-reglas-universales").con_texto("ws/AGENTS.md", "x\n"),
        {
            let mut s = nuevo("sin-reglas-universales-doc");
            s.sin_reglas = true;
            s
        },
        {
            let mut s = nuevo("sin-reglas-con-antigravity").con_dir("home/.gemini");
            s.sin_reglas = true;
            s
        },
        claude(nuevo("claude-global-existente")).con_texto(
            "home/.claude/CLAUDE.md",
            "# Reglas globales mías\n\n@~/.claude/otro.md\n",
        ),
        claude(nuevo("claude-global-con-bloque-editado")).con_texto(
            "home/.claude/CLAUDE.md",
            &format!("antes\n\n{}\n\ndespués\n", marcado("editado")),
        ),
        claude(nuevo("claude-global-con-bloque-viejo")).con_texto(
            "home/.claude/CLAUDE.md",
            "<!-- MIURA-RECALL:START -->\nx\n<!-- MIURA-RECALL:END -->\n",
        ),
        nuevo("fosil-en-el-workspace")
            .con_texto("ws/.agents/rules/engram.md", "fósil")
            .con_texto("ws/.agents/rules/otra.md", "se queda"),
        nuevo("fosil-en-la-raiz").con_texto("raiz/.agents/rules/engram.md", "fósil"),
        nuevo("fosil-en-los-dos-sitios")
            .con_texto("raiz/.agents/rules/engram.md", "fósil")
            .con_texto("ws/.agents/rules/engram.md", "fósil 2"),
        nuevo("fosil-con-raiz-como-workspace")
            .con_cwd("raiz")
            .con_texto("raiz/.agents/rules/engram.md", "fósil"),
    ]
}

/// Copias de seguridad acumuladas (poda) y ficheros al día.
pub fn respaldos() -> Vec<Estado> {
    let copias = |e: Estado, ruta: &str, contenido: &str| {
        let mut e = e;
        for sufijo in [
            ".bak-2020-01-01T00-00-00-000Z",
            ".bak-2021-01-01T00-00-00-000Z",
            ".bak-2022-01-01T00-00-00-000Z",
            ".bak-2023-01-01T00-00-00-000Z",
            ".bak",
            ".bak-manual",
            ".bak-2020-01-01T00:00:00.000Z",
        ] {
            let nombre = format!("{ruta}{sufijo}");
            if !nombre.contains(':') {
                e = e.con_texto(&nombre, contenido);
            }
        }
        e.con_texto(&format!("{ruta}.otra"), "no es copia")
    };
    let mut v = Vec::new();
    // Ficheros que se REESCRIBEN: la poda va con la escritura.
    for (nombre, ruta) in [
        ("poda-claude-md-reescrito", "ws/.claude/CLAUDE.md"),
        ("poda-agents-md-fusionado", "ws/AGENTS.md"),
    ] {
        v.push(copias(
            nuevo(nombre).con_texto(ruta, "viejo\n"),
            ruta,
            "copia",
        ));
    }
    v.push(copias(
        claude(nuevo("poda-settings-y-mcp-y-global"))
            .con_texto("home/.claude/settings.json", SETTINGS_AJENO),
        "home/.claude/settings.json",
        "{}",
    ));
    let v2 = copias(
        copias(
            claude(nuevo("poda-mcp-json")).con_texto("ws/.mcp.json", "{}"),
            "ws/.mcp.json",
            "{}",
        ),
        "home/.claude/CLAUDE.md",
        "",
    );
    v.push(v2.con_texto("home/.claude/CLAUDE.md", "mío\n"));
    v.push(copias(
        nuevo("poda-env-reescrito").con_texto("raiz/.env", "A=1\n"),
        "raiz/.env",
        "A=0\n",
    ));
    v.push(copias(
        nuevo("poda-gemini-y-hooks-antigravity").con_dir("home/.gemini/config"),
        "home/.gemini/GEMINI.md",
        "g",
    ));
    v.push(copias(
        copias(
            nuevo("poda-hooks-json-antigravity")
                .con_dir("home/.gemini/config")
                .con_texto("home/.gemini/config/hooks.json", "{}"),
            "home/.gemini/config/hooks.json",
            "{}",
        ),
        "home/.gemini/GEMINI.md",
        "g",
    ));
    v.push(copias(
        nuevo("poda-env-completo-al-dia").con_texto("raiz/.env", &env_completo()),
        "raiz/.env",
        "A=0\n",
    ));
    v
}

/// Skills enlazados.
pub fn skills() -> Vec<Estado> {
    let skill =
        |e: Estado, n: &str| e.con_texto(&format!("ws/.claude/skills/{n}/SKILL.md"), "# skill\n");
    vec![
        skill(
            skill(nuevo("skills-crea-enlaces").con_dir("home/.claude"), "a"),
            "b",
        ),
        skill(nuevo("skills-sin-home-claude"), "a"),
        skill(
            nuevo("skills-enlace-correcto")
                .con_dir("home/.claude")
                .con_enlace("home/.claude/skills/a", "ws/.claude/skills/a"),
            "a",
        ),
        skill(
            nuevo("skills-enlace-a-otro-sitio")
                .con_dir("home/.claude")
                .con_enlace("home/.claude/skills/a", "ws/otro/a"),
            "a",
        ),
        skill(
            nuevo("skills-directorio-real-en-destino")
                .con_dir("home/.claude")
                .con_texto("home/.claude/skills/a/mio.md", "real"),
            "a",
        ),
        skill(
            nuevo("skills-fichero-real-en-destino")
                .con_dir("home/.claude")
                .con_texto("home/.claude/skills/a", "fichero"),
            "a",
        ),
        nuevo("skills-carpeta-sin-skill-md")
            .con_dir("home/.claude")
            .con_texto("ws/.claude/skills/x/otro.md", "no skill"),
        skill(
            nuevo("skills-mezcla-claude-env")
                .con_dir("home/.claude")
                .con_env("CLAUDECODE", "1")
                .con_claude("2.1.400")
                .con_texto("home/.claude/skills/z/SKILL.md", "ajeno"),
            "a",
        ),
        skill(
            nuevo("skills-nombres-no-ascii").con_dir("home/.claude"),
            "ñandú con espacios",
        ),
        nuevo("skills-fichero-suelto-en-skills")
            .con_dir("home/.claude")
            .con_texto("ws/.claude/skills/suelto.md", "x"),
    ]
}

/// El ejecutable: compilado, instalado, alterado.
pub fn ejecutable() -> Vec<Estado> {
    vec![
        claude(nuevo("exe-solo-compilado")),
        claude(nuevo("exe-instalado-igual-y-compilado")).con_exe_bin(ExeBin::Igual),
        claude(nuevo("exe-instalado-alterado-y-compilado")).con_exe_bin(ExeBin::Alterado),
        {
            let mut e = claude(nuevo("exe-solo-instalado")).con_exe_bin(ExeBin::Igual);
            e.exe_target = false;
            e
        },
        // `Estado::nuevo` ya trae el compilado puesto (`exe_target = true`).
        nuevo("exe-sin-hooks-no-lo-necesita"),
        {
            let mut e = claude(nuevo("exe-solo-instalado-alterado")).con_exe_bin(ExeBin::Alterado);
            e.exe_target = false;
            e
        },
        claude(nuevo("exe-con-apartados-de-pasadas-anteriores"))
            .con_exe_bin(ExeBin::Igual)
            .con_bytes("raiz/bin/engram-viejo-1-2", b"x")
            .con_bytes("raiz/bin/.engram-nuevo-1-2", b"y")
            .con_texto("raiz/bin/hook-stop.js", "ajeno"),
    ]
}

/// Estados al azar de semilla fija: combinaciones de todo lo anterior.
pub fn al_azar(semilla: u64, n: usize) -> Vec<Estado> {
    let mut az = Azar::new(semilla);
    let fragmentos_settings = [
        SETTINGS_AJENO.to_string(),
        settings_con_ordenes_viejas("{RAIZ_F}", "/bin/"),
        "{}".to_string(),
        r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"\"{EXE_J}\" hook stop","timeout":10}]}]}}"#.to_string(),
        toque_cableado_json(),
        r#"{"permissions":{"allow":["mcp__miura-recall__x","a"]},"model":"m"}"#.to_string(),
    ];
    let mcps = [
        r#"{"mcpServers":{"engram":{"command":"node","args":["{RAIZ_F}/src/server.js"],"env":{"A":"1"}}}}"#,
        r#"{"mcpServers":{"engram":{"command":"otro"}}}"#,
        r#"{"mcpServers":{"miura-recall":{"command":"node","args":["{RAIZ_F}/src/server.js"]}}}"#,
        "{}",
        r#"{"mcpServers":{"engram":{"command":"{EXE_J}","args":["mcp"],"env":{}}}}"#,
    ];
    let envs = [
        "",
        "ENGRAM_RERANKER=0\n",
        "MIURA_RECALL_X=1\nMIURA_DEVICE=cpu\nA=b\n",
        "# ENGRAM_AUTO_DEPTH=1\nENGRAM_WAKE=0\n",
        "A=1",
    ];
    let mds = [
        "mío\n",
        "<!-- SUGO-ENGRAM:START -->\nx\n<!-- SUGO-ENGRAM:END -->\n",
        "a\n\n<!-- SUGO-ENGRAM:START -->\nx\n<!-- SUGO-ENGRAM:END -->\n\nb\n",
        "",
        "<!-- MIURA-RECALL:START -->\nx\n<!-- MIURA-RECALL:END -->",
    ];
    let mut salida = Vec::new();
    for i in 0..n {
        let mut e = nuevo(&format!("azar-{semilla}-{i}"));
        // Modo de ejecución (casi siempre aplica: es donde está lo interesante).
        e.args = match az.hasta(10) {
            0 => vec!["--dry-run".into(), "--yes".into()],
            1 => vec!["--yes".into()],
            _ => vec!["--apply".into()],
        };
        if az.chance(15) {
            e.args.push("--agents-md".into());
        }
        // Cliente.
        match az.hasta(8) {
            0..=2 => e = claude(e),
            3 => e = e.con_env("CURSOR_SESSION_ID", "s"),
            4 => e = e.con_env("ANTIGRAVITY_X", "1"),
            5 => e = e.con_texto("ws/.vscode/hooks.json", "{}"),
            6 => e = e.con_env("OLLAMA_HOST", "h"),
            _ => {}
        }
        if az.chance(30) {
            e = e.con_dir("home/.claude");
            if e.claude.is_none() && az.chance(70) {
                e = e.con_claude(az.elegir(&["2.1.331", "2.1.332", "2.1.500", "3.0.0"]));
            }
        }
        if az.chance(30) {
            e = e.con_dir("home/.gemini/config");
        } else if az.chance(15) {
            e = e.con_dir("home/.gemini");
        }
        if az.chance(10) {
            e = e.con_env("ENGRAM_WAKE", az.elegir(&["0", "1", "false", "", "no"]));
        }
        // Ficheros previos.
        if az.chance(55) {
            e = e.con_texto(
                "home/.claude/settings.json",
                az.elegir(&fragmentos_settings),
            );
        }
        if az.chance(40) {
            e = e.con_texto("ws/.mcp.json", az.elegir(&mcps));
        }
        if az.chance(25) {
            e = e.con_texto("home/.claude.json", az.elegir(&mcps));
        }
        if az.chance(55) {
            e = e.con_texto("raiz/.env", az.elegir(&envs));
        }
        if az.chance(45) {
            e = e.con_texto("ws/AGENTS.md", az.elegir(&mds));
        }
        if az.chance(30) {
            e = e.con_texto("home/.gemini/GEMINI.md", az.elegir(&mds));
        }
        if az.chance(30) {
            e = e.con_texto("home/.claude/CLAUDE.md", az.elegir(&mds));
        }
        if az.chance(25) {
            e = e.con_texto("ws/.claude/CLAUDE.md", az.elegir(&mds));
        }
        if az.chance(15) {
            e = e.con_texto(
                "ws/.claude/settings.local.json",
                az.elegir(&fragmentos_settings),
            );
        }
        if az.chance(15) {
            e = e.con_texto("ws/.agents/rules/engram.md", "fósil");
        }
        if az.chance(15) {
            e = e.con_texto("raiz/.agents/rules/engram.md", "fósil");
        }
        if az.chance(25) {
            let ruta = *az.elegir(&[
                "raiz/.env",
                "ws/AGENTS.md",
                "home/.claude/settings.json",
                "ws/.mcp.json",
                "ws/.claude/CLAUDE.md",
            ]);
            for k in 0..az.hasta(5) {
                e = e.con_texto(
                    &format!("{ruta}.bak-20{:02}-01-01T00-00-00-000Z", 10 + k),
                    "copia",
                );
            }
        }
        if az.chance(20) {
            e = e.con_texto("ws/.claude/skills/uno/SKILL.md", "# s\n");
            if az.chance(40) {
                e = e.con_enlace("home/.claude/skills/uno", "ws/.claude/skills/uno");
            }
        }
        // Ejecutable.
        match az.hasta(5) {
            0 => e = e.con_exe_bin(ExeBin::Igual),
            1 => e = e.con_exe_bin(ExeBin::Alterado),
            _ => {}
        }
        if az.chance(10) {
            e = e.con_cwd("raiz");
        }
        salida.push(e);
    }
    salida
}

/// Sesiones interactivas: cada respuesta se escribe al verse su pregunta, no por tiempo (ver `banco::lanzar`).
/// Preguntas en orden: ¿Es correcto?, [ruta del workspace si se corre desde la raíz], temas,
/// [clave de API si no es Claude Code], [ámbito de los hooks si es Claude Code], ¿Aplicar?
pub fn interactivos() -> Vec<Estado> {
    let con = |n: &str, stdin: &str| {
        let mut e = nuevo(n).con_args(&[]);
        e.stdin = Some(stdin.to_string());
        e
    };
    let con_claude = |n: &str, stdin: &str| {
        let mut e = claude(nuevo(n)).con_args(&[]);
        e.stdin = Some(stdin.to_string());
        e
    };
    vec![
        con("inter-todo-por-defecto-no-aplica", "\n\n\n\n"),
        con(
            "inter-aplica-con-temas-y-clave",
            "s\nrust, arquitectura\nMI-CLAVE\ns\n",
        ),
        con("inter-aplica-con-si-largo", "SÍ\n\n\nyes\n"),
        con("inter-cancela-en-el-cliente", "n\n"),
        con("inter-cliente-no-con-n-mayuscula", "N\n"),
        con("inter-respuesta-rara-es-no", "quizá\n"),
        con(
            "inter-respuesta-con-espacios",
            "  s  \n  tema uno ,tema dos  \n   \n  s \n",
        ),
        con_claude("inter-claude-ambito-global", "\ntemas\n\ns\n"),
        con_claude("inter-claude-ambito-proyecto", "\ntemas\nn\ns\n"),
        con_claude("inter-claude-no-aplica", "\n\n\nn\n"),
        con("inter-dry-run-con-preguntas", "\n\n\n").con_args(&["--dry-run"]),
        {
            let mut e =
                con("inter-desde-la-raiz-pide-workspace", "\n{WS}\n\n\ns\n").con_cwd("raiz");
            e.args = vec![];
            e
        },
        {
            let mut e = con("inter-desde-la-raiz-enter-es-aqui", "\n\n\n\ns\n").con_cwd("raiz");
            e.args = vec![];
            e
        },
        con("inter-sin-respuestas-fin-de-entrada", ""),
        con("inter-se-corta-a-mitad", "\n\n"),
        con("inter-con-yes-no-pregunta-nada", "s\ns\n").con_args(&["--yes"]),
    ]
}
