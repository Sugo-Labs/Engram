//! Ficheros que el instalador no puede interpretar.
//!
//! Node los regenera desde vacío (perdiendo lo ajeno) o los reescribe sustituyendo los bytes que
//! no son UTF-8; Rust se detiene en esa acción, deja el fichero BYTE A BYTE intacto, lo dice con el
//! nombre del fichero y la causa, y sigue con el resto del plan (código de salida 1).

use super::estado::Estado;

/// Un estado con ficheros ilegibles.
pub struct Ilegible {
    /// Estado inicial.
    pub estado: Estado,
    /// Rutas lógicas de los ficheros que deben quedar intactos.
    pub intactos: Vec<&'static str>,
    /// Código de salida esperado de Rust: 1 si alguna acción se detuvo; 0 si el fichero solo se
    /// LEE (`~/.claude.json`) y basta con avisar.
    pub codigo: i32,
}

fn claude(n: &str) -> Estado {
    Estado::nuevo(n)
        .con_env("CLAUDECODE", "1")
        .con_dir("home/.claude")
        .con_claude("2.1.400")
}

/// Casos de ficheros ilegibles y casos vacíos donde Node y Rust coinciden.
pub fn ilegibles() -> Vec<Ilegible> {
    let caso = |estado: Estado, intactos: &[&'static str]| Ilegible {
        codigo: i32::from(!intactos.is_empty() && intactos != ["home/.claude.json"]),
        estado,
        intactos: intactos.to_vec(),
    };
    let con_comentarios = "// mis ajustes\n{\n  \"model\": \"opus\", // el que uso\n  \"hooks\": { \"Notification\": [] },\n}\n";
    vec![
        caso(
            claude("ilegible-settings-con-comentarios")
                .con_texto("home/.claude/settings.json", con_comentarios),
            &["home/.claude/settings.json"],
        ),
        caso(
            claude("ilegible-settings-coma-final")
                .con_texto("home/.claude/settings.json", "{\"a\":1,}"),
            &["home/.claude/settings.json"],
        ),
        caso(
            claude("ilegible-settings-truncado")
                .con_texto("home/.claude/settings.json", "{\"hooks\":{\"Stop\":[{"),
            &["home/.claude/settings.json"],
        ),
        caso(
            claude("ilegible-settings-con-bom")
                .con_texto("home/.claude/settings.json", "\u{feff}{\"model\":\"opus\"}"),
            &["home/.claude/settings.json"],
        ),
        caso(
            claude("ilegible-settings-raiz-lista").con_texto("home/.claude/settings.json", "[1,2]"),
            &["home/.claude/settings.json"],
        ),
        caso(
            claude("ilegible-settings-hooks-cadena")
                .con_texto("home/.claude/settings.json", "{\"hooks\":\"x\",\"a\":1}"),
            &["home/.claude/settings.json"],
        ),
        caso(
            claude("ilegible-settings-no-utf8")
                .con_bytes("home/.claude/settings.json", b"{\"a\":\"\xff\xfe\"}"),
            &["home/.claude/settings.json"],
        ),
        caso(
            claude("ilegible-mcp-json-corrupto").con_texto("ws/.mcp.json", "{\"mcpServers\": {"),
            &["ws/.mcp.json"],
        ),
        caso(
            claude("ilegible-mcp-servers-cadena")
                .con_texto("ws/.mcp.json", "{\"mcpServers\":\"x\"}"),
            &["ws/.mcp.json"],
        ),
        caso(
            Estado::nuevo("ilegible-hooks-json-de-antigravity")
                .con_dir("home/.gemini/config")
                .con_texto("home/.gemini/config/hooks.json", "{\"otro\": ["),
            &["home/.gemini/config/hooks.json"],
        ),
        caso(
            claude("ilegible-settings-local-con-comentarios").con_texto(
                "ws/.claude/settings.local.json",
                "{ // x\n \"permissions\": {\"allow\":[\"mcp__miura-recall__a\"]} }",
            ),
            &["ws/.claude/settings.local.json"],
        ),
        caso(
            claude("ilegible-claude-json-corrupto").con_texto("home/.claude.json", "{no es json"),
            &["home/.claude.json"],
        ),
        caso(
            Estado::nuevo("ilegible-agents-md-no-utf8")
                .con_bytes("ws/AGENTS.md", b"# m\xedo en latin1\n"),
            &["ws/AGENTS.md"],
        ),
        caso(
            Estado::nuevo("ilegible-env-no-utf8").con_bytes("raiz/.env", b"A=\xe9\n"),
            &["raiz/.env"],
        ),
        caso(
            Estado::nuevo("ilegible-gemini-md-no-utf8")
                .con_dir("home/.gemini")
                .con_bytes("home/.gemini/GEMINI.md", b"reglas \xff\n"),
            &["home/.gemini/GEMINI.md"],
        ),
        caso(
            claude("ilegible-claude-global-no-utf8")
                .con_bytes("home/.claude/CLAUDE.md", b"mi \xc3 global\n"),
            &["home/.claude/CLAUDE.md"],
        ),
        caso(
            claude("ilegibles-varios-a-la-vez")
                .con_texto("home/.claude/settings.json", con_comentarios)
                .con_texto("ws/.mcp.json", "{")
                .con_bytes("ws/AGENTS.md", b"\xff"),
            &["home/.claude/settings.json", "ws/.mcp.json", "ws/AGENTS.md"],
        ),
        // Vacíos o solo espacios: no hay nada que perder y Node y Rust coinciden (se parte de un
        // objeto vacío).
        caso(
            claude("vacio-settings-cero-bytes").con_texto("home/.claude/settings.json", ""),
            &[],
        ),
        caso(
            claude("vacio-settings-solo-espacios")
                .con_texto("home/.claude/settings.json", "  \n\t\n"),
            &[],
        ),
    ]
}
