//! Versión INSTALADA de Claude Code (porte de `src/claude-code-version.js`).
//!
//! El instalador solo cabla los hooks del toque en el hombro (`asyncRewake`) si Claude Code es
//! `>= 2.1.332`: en una versión anterior el campo podría ignorarse y el «oído» (que vive horas)
//! bloquearía el cierre de cada turno. Claude Code no tiene una fuente única fiable de su versión
//! desde fuera (npm, instalador nativo o extensión de editor), así que se consultan TRES y se toma
//! la MAYOR de las que respondan: una instalación vieja que convive con otra al día no debe vetar
//! el cableado, y una fuente caída tampoco.
//!
//! 1. `claude --version` en el PATH (con tope de 4 s).
//! 2. La extensión de editor `anthropic.claude-code-X.Y.Z[-plataforma]` en las carpetas de
//!    extensiones de los editores de la familia VS Code (la lista es de
//!    [`super::ubicacion_claude`]).
//! 3. La versión del transcript más reciente de `~/.claude/projects`.
//!
//! Ninguna fuente lanza: un fallo es «sin respuesta».
//!
//! Dueño también de CÓMO se lanza `claude` (ver [`ejecutor_claude_real`]); DÓNDE está su
//! ejecutable lo decide [`super::ubicacion_claude`].
//!
//! Puerta pública: [`detectar_version_claude`], [`version_claude_en_disco`], [`ejecutor_claude_real`].

use super::editores::{extensiones_con_prefijo, version_en};
use super::entorno::{EjecutorClaude, Entorno};
use super::ubicacion_claude::{del_proceso, Ubicacion, PREFIJO_EXTENSION};
use crate::hooks::transcript::{compara_version, version_claude_code};
use crate::transcripts::{carpetas_de_workspace, raiz_de_proyectos, transcripts_en};
use std::cmp::Ordering;
use std::path::Path;
use std::time::Duration;

/// Tope de `claude --version`: una consulta que no debe retrasar la instalación.
const TOPE_VERSION: Duration = Duration::from_millis(4000);

/// Tope de cualquier otra orden de `claude` (el registro del MCP arranca el programa y escribe su
/// configuración: más lento que preguntar la versión).
const TOPE_ORDEN: Duration = Duration::from_secs(30);

/// Ejecutor real: `claude <args>` con tope y sin intérprete de órdenes salvo en Windows, donde el
/// lanzador de npm es un `.cmd` que solo se resuelve con `cmd`. Dueño ÚNICO de cómo se lanza el
/// programa de Claude Code: la versión y el registro del servidor MCP pasan por aquí.
pub fn ejecutor_claude_real() -> EjecutorClaude {
    Box::new(|args| {
        let tope = if args == ["--version"] {
            TOPE_VERSION
        } else {
            TOPE_ORDEN
        };
        let salida = lanzar_el_claude_que_hay(args, tope)?;
        salida.exito().then_some(salida.stdout)
    })
}
/// Línea de `cmd` para `claude <args>`. Cada argumento con espacios o metacaracteres de `cmd` va
/// entre comillas; uno que no se puede entrecomillar con seguridad (comillas, `%`, `^`, `!`, saltos
/// de línea) se rechaza: dentro de comillas `cmd` aún expandiría `%VAR%`, así que es mejor no
/// ejecutar que ejecutar otra cosa.
#[cfg(windows)]
fn linea_cmd(args: &[&str]) -> Result<String, String> {
    let mut linea = "claude".to_string();
    for a in args {
        if a.contains(['"', '%', '^', '!', '\r', '\n']) {
            return Err(format!("argumento no apto para cmd: {a}"));
        }
        linea.push(' ');
        if a.is_empty() || a.contains([' ', '&', '|', '<', '>', '(', ')', ',', ';', '=']) {
            linea.push('"');
            linea.push_str(a);
            linea.push('"');
        } else {
            linea.push_str(a);
        }
    }
    Ok(linea)
}

#[cfg(windows)]
fn lanzar_claude(args: &[&str], tope: Duration) -> Option<crate::proceso::Resultado> {
    Some(crate::proceso::lanzar_linea_cmd(
        &linea_cmd(args).ok()?,
        tope,
    ))
}

#[cfg(not(windows))]
fn lanzar_claude(args: &[&str], tope: Duration) -> Option<crate::proceso::Resultado> {
    Some(crate::proceso::lanzar("claude", args, None, tope))
}

/// Lanza `claude` con el ejecutable que decide [`del_proceso`]. Un fichero hallado fuera del PATH
/// se lanza directo (es un `.exe` o un binario nativo: no necesita `cmd`, y así su ruta no pasa por
/// el entrecomillado de `cmd`). Con el programa en el PATH, o sin hallarlo en ningún sitio, se
/// lanza por nombre como siempre: si la búsqueda se equivoca en un caso raro (alias del sistema),
/// no se pierde lo que ya funcionaba.
fn lanzar_el_claude_que_hay(args: &[&str], tope: Duration) -> Option<crate::proceso::Resultado> {
    match del_proceso() {
        Ubicacion::Fichero(ruta) => Some(crate::proceso::lanzar(
            &ruta.to_string_lossy(),
            args,
            None,
            tope,
        )),
        Ubicacion::EnPath | Ubicacion::Ninguna => lanzar_claude(args, tope),
    }
}

/// Primer `X.Y.Z` de un texto (`match(/\d+\.\d+\.\d+/)`).
fn extraer_version(texto: &str) -> Option<String> {
    let b = texto.as_bytes();
    (0..b.len())
        .filter(|&i| b[i].is_ascii_digit())
        .find_map(|i| version_en(b, i).map(|n| texto[i..i + n].to_string()))
}

/// Mayor versión entre las carpetas `anthropic.claude-code-X.Y.Z*` de las extensiones de editor.
fn version_extension(home: &str) -> Option<String> {
    let mut mayor: Option<String> = None;
    for e in extensiones_con_prefijo(home, PREFIJO_EXTENSION) {
        if mayor
            .as_deref()
            .is_none_or(|m| compara_version(&e.version, m) == Ordering::Greater)
        {
            mayor = Some(e.version);
        }
    }
    mayor
}

/// Versión del transcript más reciente de cualquier proyecto (la de la última sesión que corrió).
fn version_ultimo_transcript(home: &str) -> Option<String> {
    let raiz = raiz_de_proyectos(Path::new(home));
    let mut mejor: Option<(std::path::PathBuf, f64)> = None;
    for dir in carpetas_de_workspace(&raiz).ok()? {
        // Una carpeta de proyecto ilegible (permisos, borrada a mitad) no debe tirar la búsqueda
        // entera: las demás pueden tener la versión (M8b-10).
        let Ok(transcripts) = transcripts_en(&dir, 0.0) else {
            continue;
        };
        for t in transcripts {
            // Estable: ante un empate gana el primero en el orden de lectura.
            if mejor.as_ref().is_none_or(|(_, m)| t.mtime_ms > *m) {
                mejor = Some((t.ruta, t.mtime_ms));
            }
        }
    }
    mejor.and_then(|(ruta, _)| version_claude_code(&ruta))
}

/// Mayor versión de Claude Code detectada entre las tres fuentes; `None` si ninguna respondió.
///
/// `con_ejecutor = false` omite `claude --version` (quien no debe lanzar procesos).
pub fn detectar_version_claude(entorno: &Entorno, con_ejecutor: bool) -> Option<String> {
    let salida = if con_ejecutor {
        (entorno.ejecutor_claude)(&["--version"]).unwrap_or_default()
    } else {
        String::new()
    };
    mayor_de(&salida, &entorno.home)
}

/// Mayor versión de Claude Code que se ve EN DISCO (extensión y último transcript), sin lanzar
/// nada (`detectarVersionClaudeCode({home, ejecutor: null})`). Es la de quien vive dentro de un
/// proceso largo y no tiene un [`Entorno`] de instalador: `health` en el demonio.
pub fn version_claude_en_disco(home: &str) -> Option<String> {
    mayor_de("", home)
}

/// La mayor de las tres fuentes (`salida` vacía = sin ejecutor).
fn mayor_de(salida: &str, home: &str) -> Option<String> {
    [
        extraer_version(salida),
        version_extension(home),
        version_ultimo_transcript(home),
    ]
    .into_iter()
    .flatten()
    .fold(None, |mayor: Option<String>, v| match mayor {
        Some(m) if compara_version(&v, &m) != Ordering::Greater => Some(m),
        _ => Some(v),
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn extrae_la_primera_version() {
        assert_eq!(
            extraer_version("2.1.400 (Claude Code)\n").as_deref(),
            Some("2.1.400")
        );
        assert_eq!(
            extraer_version("v12.3.4-beta 1.2.3").as_deref(),
            Some("12.3.4")
        );
        assert_eq!(extraer_version("1.2 y 3.4.5").as_deref(), Some("3.4.5"));
        assert_eq!(extraer_version("sin versión"), None);
        assert_eq!(extraer_version(""), None);
    }

    #[cfg(windows)]
    #[test]
    fn la_linea_de_cmd_entrecomilla_y_rechaza_lo_peligroso() {
        assert_eq!(
            linea_cmd(&["mcp", "add", "--", "C:\\Mis Cosas\\engram.exe", "mcp"]).unwrap(),
            "claude mcp add -- \"C:\\Mis Cosas\\engram.exe\" mcp"
        );
        assert!(linea_cmd(&["--version"]).is_ok());
        assert!(linea_cmd(&["C:\\%TEMP%\\engram.exe"]).is_err());
        assert!(linea_cmd(&["a\"b"]).is_err());
    }
}
