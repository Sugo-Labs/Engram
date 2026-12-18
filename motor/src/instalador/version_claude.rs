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

/// Ejecutor real: `claude <args>` por su ruta completa, con tope y sin intérprete de órdenes salvo
/// para un `.cmd` de Windows (el lanzador de npm), que solo se resuelve con `cmd`. Dueño ÚNICO de
/// cómo se lanza el programa de Claude Code: la versión y el registro del servidor MCP pasan por
/// aquí.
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

/// Línea de `cmd` para `<programa> <args>`. Programa y argumentos con espacios o metacaracteres de
/// `cmd` van entre comillas; uno que no se puede entrecomillar con seguridad (comillas, `%`, `^`,
/// `!`, saltos de línea) se rechaza: dentro de comillas `cmd` aún expandiría `%VAR%`, así que es
/// mejor no ejecutar que ejecutar otra cosa. Sirve igual para `claude` y para la orden `.cmd` de un
/// editor.
#[cfg(windows)]
pub(super) fn linea_cmd(programa: &str, args: &[&str]) -> Result<String, String> {
    let mut linea = String::new();
    for (i, a) in std::iter::once(&programa).chain(args.iter()).enumerate() {
        if a.contains(['"', '%', '^', '!', '\r', '\n']) {
            return Err(format!("argumento no apto para cmd: {a}"));
        }
        if i > 0 {
            linea.push(' ');
        }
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

/// Lanza `programa` (una ruta) con `args` y dice si terminó con código 0. Es el lanzador de las
/// órdenes de consola de los editores.
pub(super) fn lanzar_programa(programa: &Path, args: &[&str], tope: Duration) -> bool {
    lanzar_ruta(programa, args, None, tope).is_some_and(|r| r.exito())
}

/// Lanza el programa de la RUTA COMPLETA `programa` con `args`, en `directorio` (el del proceso si
/// es `None`). Dueño único de cómo se lanza un programa hallado en disco, para `claude` y para las
/// órdenes de los editores. En Windows un `.cmd` o `.bat` (los lanzadores de npm y de los editores)
/// solo lo resuelve `cmd`, así que va por [`crate::proceso::lanzar_linea_cmd`] con su ruta
/// completa; lo demás se lanza directo. `None` si la línea de `cmd` no se puede componer con
/// seguridad ([`linea_cmd`]).
fn lanzar_ruta(
    programa: &Path,
    args: &[&str],
    directorio: Option<&Path>,
    tope: Duration,
) -> Option<crate::proceso::Resultado> {
    let texto = programa.to_string_lossy();
    #[cfg(windows)]
    {
        let por_cmd = programa
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        if por_cmd {
            return Some(crate::proceso::lanzar_linea_cmd(
                &linea_cmd(&texto, args).ok()?,
                directorio,
                tope,
            ));
        }
    }
    Some(crate::proceso::lanzar(&texto, args, directorio, tope))
}

/// Lanza `claude` por la ruta completa que decide [`del_proceso`]; si no la encontró, no lanza nada.
fn lanzar_el_claude_que_hay(args: &[&str], tope: Duration) -> Option<crate::proceso::Resultado> {
    lanzar_claude_en(&del_proceso(), args, None, tope)
}

/// Lanza `claude` desde `ubicacion`, SIEMPRE por su ruta completa.
///
/// Causa raíz (10): con el programa en el PATH se lanzaba por su nombre desnudo a través de `cmd`,
/// que busca primero en la carpeta actual: ejecutar `engram instalar` desde un repositorio con un
/// `claude.cmd` ejecutaba ese fichero. Ahora la búsqueda ([`super::ejecutables::en_path`]) da la
/// ruta y sin ruta no se lanza nada (antes, «por si acaso», se probaba por nombre).
fn lanzar_claude_en(
    ubicacion: &Ubicacion,
    args: &[&str],
    directorio: Option<&Path>,
    tope: Duration,
) -> Option<crate::proceso::Resultado> {
    match ubicacion {
        Ubicacion::EnPath(ruta) | Ubicacion::Fichero(ruta) => {
            lanzar_ruta(ruta, args, directorio, tope)
        }
        Ubicacion::Ninguna => None,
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

    /// 10: con un cebo `.cmd` del mismo nombre en la carpeta de trabajo, se ejecuta el del PATH por
    /// su ruta completa y el cebo no (su testigo no aparece). Las entradas relativas del PATH no
    /// cuentan y sin ubicación no se lanza nada. Nombre inventado: el `claude` real no se toca.
    #[cfg(windows)]
    #[test]
    fn se_lanza_por_ruta_completa_y_el_cebo_de_la_carpeta_actual_no_se_ejecuta() {
        use super::super::ejecutables::en_path;
        use crate::tuberia::Plataforma;
        let base = std::env::temp_dir().join(format!("engram-vc-cebo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (trabajo, en_el_path) = (base.join("trabajo"), base.join("path"));
        std::fs::create_dir_all(&trabajo).unwrap();
        std::fs::create_dir_all(&en_el_path).unwrap();
        let guion = |testigo: &str| format!("@echo off\r\necho x> \"%~dp0{testigo}\"\r\n");
        std::fs::write(trabajo.join("zzengram-inventado.cmd"), guion("testigo")).unwrap();
        std::fs::write(en_el_path.join("zzengram-inventado.cmd"), guion("bueno")).unwrap();
        let path = format!(".;trabajo;{}", en_el_path.display());
        let hallado = en_path(Plataforma::Windows, Some(&path), None, "zzengram-inventado");
        assert_eq!(hallado, Some(en_el_path.join("zzengram-inventado.cmd")));
        let r = lanzar_claude_en(
            &Ubicacion::EnPath(hallado.unwrap()),
            &["--version"],
            Some(&trabajo),
            TOPE_ORDEN,
        )
        .unwrap();
        assert!(r.exito(), "{r:?}");
        assert!(en_el_path.join("bueno").exists());
        assert!(!trabajo.join("testigo").exists(), "se ejecutó el cebo");
        assert!(lanzar_claude_en(
            &Ubicacion::Ninguna,
            &["--version"],
            Some(&trabajo),
            TOPE_ORDEN
        )
        .is_none());
        assert!(!trabajo.join("testigo").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(windows)]
    #[test]
    fn la_linea_de_cmd_entrecomilla_y_rechaza_lo_peligroso() {
        assert_eq!(
            linea_cmd(
                "claude",
                &["mcp", "add", "--", "C:\\Mis Cosas\\engram.exe", "mcp"]
            )
            .unwrap(),
            "claude mcp add -- \"C:\\Mis Cosas\\engram.exe\" mcp"
        );
        assert!(linea_cmd("claude", &["--version"]).is_ok());
        assert!(linea_cmd("claude", &["C:\\%TEMP%\\engram.exe"]).is_err());
        assert!(linea_cmd("claude", &["a\"b"]).is_err());
    }
}
