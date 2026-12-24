//! `engram instalar --detectar [--verbose] [--json]`: informe de qué cliente corre este proceso y
//! qué estrategia (PUSH o PULL) le toca (porte de la salida de `bin/detect-ide.js`).
//!
//! Cáscara fina sobre [`super::deteccion`], que es el dueño de la heurística, de las capacidades y de
//! las recomendaciones: aquí solo se presentan (texto humano y JSON) y se analizan los argumentos.
//!
//! Divergencia con Node: el campo «MCP Server» no sondea puertos con `curl` (Node probaba
//! 3030-3032): el servidor de Rust es stdio puro y no abre ninguno, así que siempre es
//! `not detected`. Los textos del informe se conservan en inglés y con su orden: quien automatiza
//! la lectura (extensión, scripts) los compara tal cual.
//!
//! Puerta pública: [`ejecutar_con`], [`ejecutar_proceso`].

use std::io::Write;

use super::deteccion::{detectar, Deteccion};
use super::entorno::Entorno;
use super::orden_en_path::orden;
use super::version_claude;
use crate::argumentos::Leidos;
use crate::json::{escribir_sangrado, objeto, Valor};
use crate::rutas::Rutas;

/// Valor de `capabilities.mcp_server`: Rust no sondea puertos (ver la cabecera).
const MCP: &str = "not detected";

fn texto(v: &str) -> Valor {
    Valor::Texto(v.to_owned())
}

/// Pares clave-valor como objeto JSON (`env_vars`, `config_files`).
fn pares(p: impl Iterator<Item = (&'static str, String)>) -> Valor {
    let mut o = crate::json::Objeto::new();
    for (k, v) in p {
        o.insertar(k, Valor::Texto(v));
    }
    Valor::Objeto(o)
}

/// El informe como JSON, con las claves y el orden de `detectIDE`.
fn informe_json(d: &Deteccion) -> Valor {
    objeto([
        ("detected", texto(d.cliente.nombre())),
        ("confidence", Valor::Numero(f64::from(d.confianza))),
        (
            "capabilities",
            objeto([
                ("has_hooks", Valor::Booleano(d.tiene_hooks)),
                ("has_injection", Valor::Booleano(d.tiene_inyeccion)),
                ("can_push", Valor::Booleano(d.puede_empujar)),
                ("can_pull", Valor::Booleano(d.puede_tirar)),
                ("reads_agents_md", Valor::Booleano(d.lee_agents_md)),
                ("mcp_server", texto(MCP)),
            ]),
        ),
        ("env_vars", pares(d.variables.iter().cloned())),
        (
            "config_files",
            pares(d.ficheros.iter().map(|(k, v)| (*k, (*v).to_owned()))),
        ),
        (
            "tooling",
            objeto([("antigravity", Valor::Booleano(d.antigravity_instalado))]),
        ),
        ("strategy", texto(d.estrategia())),
        (
            "recommendations",
            Valor::Lista(d.recomendaciones.iter().map(|r| texto(r)).collect()),
        ),
    ])
}

/// `✓`/`✗` de una capacidad.
fn marca(b: bool) -> &'static str {
    if b {
        "✓"
    } else {
        "✗"
    }
}

/// El informe humano (cada elemento es una llamada a `console.log`: acaba en salto de línea).
fn informe_texto(d: &Deteccion, instalar: &str) -> String {
    let mut t = String::new();
    let mut linea = |s: &str| {
        t.push_str(s);
        t.push('\n');
    };
    linea("\n╔═══════════════════════════════════════════════════════════════╗");
    linea("║     SUGO Engram — IDE Detection Report                      ║");
    linea("╚═══════════════════════════════════════════════════════════════╝\n");
    linea(&format!("📱 IDE Detected: {}", d.cliente.nombre()));
    linea(&format!("   Confidence: {}%\n", d.confianza));
    linea("⚡ Capabilities:");
    linea(&format!("   Hooks:      {}", marca(d.tiene_hooks)));
    linea(&format!("   Injection:  {}", marca(d.tiene_inyeccion)));
    linea(&format!(
        "   PUSH:       {}",
        if d.puede_empujar { "✓ YES" } else { "✗ NO" }
    ));
    linea(&format!(
        "   PULL:       {}",
        if d.puede_tirar { "✓ YES" } else { "✗ NO" }
    ));
    linea(&format!("   AGENTS.md:  {}", marca(d.lee_agents_md)));
    linea(&format!("   MCP Server: {MCP}"));
    linea("");
    linea(&format!("🎯 Recommended Strategy: {}", d.estrategia()));
    linea("");
    if !d.recomendaciones.is_empty() {
        linea("💡 Recommendations:");
        for r in &d.recomendaciones {
            linea(&format!("   • {r}"));
        }
        linea("");
    }
    if !d.variables.is_empty() {
        linea("🔐 Environment Variables:");
        for (k, v) in &d.variables {
            linea(&format!("   {k}: {v}"));
        }
        linea("");
    }
    if !d.ficheros.is_empty() {
        linea("📄 Config Files:");
        for (k, v) in &d.ficheros {
            linea(&format!("   {k}: {v}"));
        }
        linea("");
    }
    linea("📋 Next Steps:");
    if d.puede_empujar {
        linea("   1. Memory-in-the-loop is active. No additional setup needed.");
        linea("   2. Claude will see memories in context automatically.");
    } else if d.puede_tirar {
        // D-732: la plantilla PULL no es un fichero que copiar: la genera el instalador.
        linea(&format!(
            "   1. Run `{instalar}` to generate .claude/CLAUDE.md (PULL strategy)."
        ));
        linea("   2. Edit the template with your project-specific keywords.");
        linea("   3. On first message, Claude will invoke recall() automatically.");
    }
    // Antigravity tiene carril PUSH propio: hooks nativos de su configuración. Recomendar aquí la
    // plantilla PULL mandaría al usuario a copiar un fichero a mano en vez de a cablear el bueno.
    if d.antigravity_instalado {
        linea(&format!(
            "   • Antigravity detectado: cablea su carril PUSH con `{instalar}`"
        ));
        linea("     (escribe SessionStart + PreInvocation + PostToolUse + Stop en ~/.gemini/config/hooks.json;");
        linea("     el PULL de ~/.gemini/GEMINI.md queda de respaldo).");
    }
    linea("");
    linea("📚 Resources:");
    linea("   • docs/HOOK-CONFIG-PROTOCOL.md — Protocolo agnóstico y contrato de Antigravity");
    linea("   • docs/universal-agent-rules.md — Reglas de arranque (carril PULL)");
    linea("");
    t
}

/// Ejecuta el diagnóstico sobre `entorno`. Código de salida: 0 hecho, 1 si no se pudo escribir el
/// JSON. La lectura de argumentos (y su código 2) es de `opciones::GRAMATICA`.
pub fn ejecutar_con(
    l: &Leidos,
    entorno: &Entorno,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let (json, verboso) = (l.hay("json"), l.hay("verbose"));
    if verboso {
        let _ = writeln!(out, "[detect-ide] Starting detection...");
    }
    let d = detectar(entorno);
    if verboso {
        let _ = writeln!(out, "[detect-ide] Detection complete.");
    }
    if json {
        return match escribir_sangrado(&informe_json(&d)) {
            Ok(t) => {
                let _ = writeln!(out, "{t}");
                0
            }
            Err(e) => {
                let _ = writeln!(err, "✗ {e}");
                1
            }
        };
    }
    let _ = out.write_all(informe_texto(&d, &orden(entorno, "instalar --apply")).as_bytes());
    0
}

/// Punto de entrada del ejecutable (lo llama `instalar` cuando lleva `--detectar`).
pub fn ejecutar_proceso(l: &Leidos) -> i32 {
    // La detección no usa la raíz de instalación ni `claude --version`; el entorno las pide por
    // construcción y aquí no se usan.
    let raiz = Rutas::detectar()
        .map(|r| r.raiz().to_string_lossy().into_owned())
        .unwrap_or_default();
    let entorno = match Entorno::del_proceso(raiz, version_claude::ejecutor_claude_real()) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("✗ {e}");
            return 1;
        }
    };
    ejecutar_con(l, &entorno, &mut std::io::stdout(), &mut std::io::stderr())
}
