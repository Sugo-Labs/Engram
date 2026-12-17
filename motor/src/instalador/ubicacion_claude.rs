//! Dónde está el ejecutable de Claude Code: dueño ÚNICO de la búsqueda y de las carpetas de
//! extensiones de editor.
//!
//! Por qué existe: el instalador lanzaba `claude` siempre POR NOMBRE, así que quien usa Claude Code
//! solo como extensión de VS Code (sin `claude` en el PATH, aunque el programa exista dentro de la
//! extensión) no podía retirar el registro viejo del servidor MCP: el cliente se quedaba lanzando
//! la 4.x de Node mientras los hooks ya iban a la 5.0, sin que nada lo dijera. Quien necesite
//! «con qué se lanza `claude`» o «qué versiones de la extensión hay» se lo pide a este módulo; la
//! versión instalada ([`super::version_claude`]) y el registro del MCP ([`super::mcp`]) no
//! repiten la búsqueda.
//!
//! Orden de búsqueda, de más a menos preferente:
//! 1. `claude` en el PATH (el comportamiento de siempre: si está, nada cambia);
//! 2. la instalación nativa de usuario, `<home>/.local/bin/claude[.exe]`;
//! 3. el binario que trae la extensión de los editores de la familia VS Code,
//!    `<home>/<editor>/extensions/anthropic.claude-code-<versión>-<plataforma>/resources/native-binary/claude[.exe]`,
//!    con la versión MÁS ALTA que tenga el fichero (comparación numérica, no alfabética).
//!
//! Solo la ruta de Windows del punto 3 (`.vscode`) está verificada en una máquina real; las de
//! macOS y Linux y las de los demás editores siguen el mismo esquema de carpetas pero no se han
//! comprobado. Por eso un candidato que no exista simplemente se salta: una ruta supuesta que
//! falle no puede romper la búsqueda.
//!
//! Puerta pública: [`Ubicacion`], [`localizar`], [`de_entorno`], [`del_proceso`],
//! [`SIN_EJECUTABLE`].

use super::editores::extensiones_con_prefijo;
use super::entorno::Entorno;
use crate::config::Config;
use crate::hooks::transcript::compara_version;
use crate::rutas::directorio_personal;
use crate::tuberia::Plataforma;
use std::cmp::Ordering;
use std::path::{Path, PathBuf};

/// Prefijo (en minúsculas) de la carpeta de la extensión de Claude Code.
pub(super) const PREFIJO_EXTENSION: &str = "anthropic.claude-code-";

/// Frase que explica POR QUÉ no se puede lanzar `claude` cuando [`localizar`] no encontró nada.
/// Dueña de la redacción para que todos los avisos digan lo mismo.
pub const SIN_EJECUTABLE: &str =
    "No se ha encontrado el ejecutable de Claude Code ni en el PATH ni en la extensión de tu editor";

/// Resultado de la búsqueda.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ubicacion {
    /// Está en el PATH: se lanza por su nombre.
    EnPath,
    /// No está en el PATH pero se encontró este fichero.
    Fichero(PathBuf),
    /// No se encontró en ningún sitio.
    Ninguna,
}

/// Nombre del ejecutable de Claude Code en `plataforma` (no el nuestro: ver
/// [`super::entorno::nombre_ejecutable`]).
fn nombre_de_claude(plataforma: Plataforma) -> &'static str {
    match plataforma {
        Plataforma::Windows => "claude.exe",
        Plataforma::Posix => "claude",
    }
}

/// ¿Hay un `claude` ejecutable en alguna carpeta del PATH? En Windows también cuentan los
/// lanzadores `.cmd`/`.bat` que deja npm.
fn esta_en_path(plataforma: Plataforma, path: Option<&str>) -> bool {
    let (separador, nombres): (char, &[&str]) = match plataforma {
        Plataforma::Windows => (
            ';',
            &["claude.exe", "claude.cmd", "claude.bat", "claude.com"],
        ),
        Plataforma::Posix => (':', &["claude"]),
    };
    path.is_some_and(|p| {
        p.split(separador)
            .map(|d| d.trim().trim_matches('"'))
            .filter(|d| !d.is_empty())
            .any(|d| nombres.iter().any(|n| Path::new(d).join(n).is_file()))
    })
}

/// El binario de la extensión de versión más alta que de verdad exista. Ante un empate gana el
/// primero en el orden de lectura.
fn de_extension(home: &str, nombre: &str) -> Option<PathBuf> {
    let mut mejor: Option<(String, PathBuf)> = None;
    for e in extensiones_con_prefijo(home, PREFIJO_EXTENSION) {
        let binario = e
            .carpeta
            .join("resources")
            .join("native-binary")
            .join(nombre);
        if !binario.is_file() {
            continue;
        }
        if mejor
            .as_ref()
            .is_none_or(|(v, _)| compara_version(&e.version, v) == Ordering::Greater)
        {
            mejor = Some((e.version, binario));
        }
    }
    mejor.map(|(_, ruta)| ruta)
}

/// Busca el ejecutable de Claude Code. `path` es el valor de la variable `PATH` y `home` el
/// directorio personal; sin `home` solo se mira el PATH (nunca una ruta relativa al directorio de
/// trabajo). No lanza nada: solo consulta el disco.
pub fn localizar(plataforma: Plataforma, path: Option<&str>, home: Option<&str>) -> Ubicacion {
    if esta_en_path(plataforma, path) {
        return Ubicacion::EnPath;
    }
    let Some(home) = home else {
        return Ubicacion::Ninguna;
    };
    let nombre = nombre_de_claude(plataforma);
    let nativo = Path::new(home).join(".local").join("bin").join(nombre);
    if nativo.is_file() {
        return Ubicacion::Fichero(nativo);
    }
    de_extension(home, nombre).map_or(Ubicacion::Ninguna, Ubicacion::Fichero)
}

/// [`localizar`] con el PATH y el directorio personal del [`Entorno`] del instalador (inyectables
/// en las pruebas).
pub fn de_entorno(entorno: &Entorno) -> Ubicacion {
    localizar(
        entorno.plataforma,
        entorno.variable("PATH"),
        Some(&entorno.home),
    )
}

/// [`localizar`] con el entorno del proceso en marcha: lo usa el ejecutor real, que se construye
/// antes que el [`Entorno`] y por eso no puede pedírselo.
pub fn del_proceso() -> Ubicacion {
    // `std::env::var` y no `Config`: en Windows la variable se llama `Path` y solo la biblioteca
    // estándar la busca sin distinguir mayúsculas.
    let path = std::env::var("PATH").ok();
    let config = Config::desde_proceso();
    localizar(
        Plataforma::actual(),
        path.as_deref(),
        directorio_personal(&config).as_deref(),
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Carpeta temporal vacía y propia de la prueba.
    fn carpeta(nombre: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("engram-ubic-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn fichero(ruta: &Path) {
        std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
        std::fs::write(ruta, b"x").unwrap();
    }

    fn home(base: &Path) -> String {
        base.to_string_lossy().into_owned()
    }

    fn nombre() -> &'static str {
        nombre_de_claude(Plataforma::actual())
    }

    /// Ruta del binario de la extensión `version` bajo `editor`.
    fn binario_de_extension(base: &Path, editor: &str, version: &str) -> PathBuf {
        base.join(editor)
            .join("extensions")
            .join(format!("anthropic.claude-code-{version}-prueba"))
            .join("resources")
            .join("native-binary")
            .join(nombre())
    }

    #[test]
    fn el_path_manda_sobre_todo_lo_demas() {
        let base = carpeta("path");
        fichero(&base.join("bin").join(nombre()));
        fichero(&base.join(".local").join("bin").join(nombre()));
        fichero(&binario_de_extension(&base, ".vscode", "2.1.351"));
        let sep = if cfg!(windows) { ";" } else { ":" };
        let path = format!("{sep}{}{sep}", base.join("bin").display());
        assert_eq!(
            localizar(Plataforma::actual(), Some(&path), Some(&home(&base))),
            Ubicacion::EnPath
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn sin_path_gana_la_instalacion_nativa_y_despues_la_extension() {
        let base = carpeta("nativa");
        fichero(&binario_de_extension(&base, ".vscode", "2.1.351"));
        let h = home(&base);
        assert_eq!(
            localizar(Plataforma::actual(), None, Some(&h)),
            Ubicacion::Fichero(binario_de_extension(&base, ".vscode", "2.1.351"))
        );
        let nativo = base.join(".local").join("bin").join(nombre());
        fichero(&nativo);
        assert_eq!(
            localizar(Plataforma::actual(), Some("/no/existe"), Some(&h)),
            Ubicacion::Fichero(nativo)
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// La versión se compara como número: 2.1.99 es MENOR que 2.1.351 aunque «9» > «3» como texto.
    #[test]
    fn con_varias_versiones_gana_la_mas_alta_en_cualquier_editor() {
        let base = carpeta("versiones");
        fichero(&binario_de_extension(&base, ".vscode", "2.1.99"));
        fichero(&binario_de_extension(&base, ".cursor", "2.1.351"));
        fichero(&binario_de_extension(&base, ".vscode", "2.1.7"));
        assert_eq!(
            localizar(Plataforma::actual(), None, Some(&home(&base))),
            Ubicacion::Fichero(binario_de_extension(&base, ".cursor", "2.1.351"))
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Una versión más alta SIN el fichero no cuenta: gana la más alta que sí lo tiene.
    #[test]
    fn un_candidato_sin_fichero_se_salta() {
        let base = carpeta("saltar");
        fichero(&binario_de_extension(&base, ".vscode", "2.1.99"));
        std::fs::create_dir_all(
            base.join(".vscode")
                .join("extensions")
                .join("anthropic.claude-code-2.1.351-prueba"),
        )
        .unwrap();
        assert_eq!(
            localizar(Plataforma::actual(), None, Some(&home(&base))),
            Ubicacion::Fichero(binario_de_extension(&base, ".vscode", "2.1.99"))
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn en_ningun_sitio_es_ninguna_y_sin_home_solo_mira_el_path() {
        let base = carpeta("ninguna");
        assert_eq!(
            localizar(Plataforma::actual(), Some(""), Some(&home(&base))),
            Ubicacion::Ninguna
        );
        fichero(&base.join(".local").join("bin").join(nombre()));
        assert_eq!(
            localizar(Plataforma::actual(), None, None),
            Ubicacion::Ninguna
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn la_version_se_lee_de_la_carpeta_de_la_extension() {
        let base = carpeta("version");
        fichero(&binario_de_extension(&base, ".windsurf", "2.1.5"));
        let e = extensiones_con_prefijo(&home(&base), PREFIJO_EXTENSION);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].version, "2.1.5");
        let _ = std::fs::remove_dir_all(&base);
    }
}
