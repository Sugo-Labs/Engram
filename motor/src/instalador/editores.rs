//! Los editores de la familia VS Code: dueño ÚNICO de qué editores hay, dónde guardan sus
//! extensiones y con qué orden de consola se manejan.
//!
//! Por qué un módulo propio: varias preguntas miran las mismas carpetas (¿dónde está el ejecutable
//! de Claude Code que trae su extensión?, ¿hay herramientas de Antigravity?, ¿qué extensión de
//! Engram tiene cada editor?) y cada una recorría `~/.vscode/extensions` por su cuenta, así que
//! añadir un editor obligaba a tocar varias listas. Quien necesite un editor se lo pide aquí.
//!
//! Verificado en un equipo real: la carpeta `.antigravity/extensions` y, en Windows, la orden
//! `%LOCALAPPDATA%\Programs\Microsoft VS Code\bin\code.cmd`. NO verificado (siguen el esquema
//! habitual de cada editor): el resto de nombres de orden y de carpetas, y las ubicaciones fijas de
//! `%ProgramFiles%` y de macOS. Una ubicación o una orden que no exista simplemente se salta.
//!
//! Puerta pública: [`EDITORES`], [`Editor`], [`carpetas_de_extensiones`], [`editores_en_uso`],
//! [`localizar_orden`], [`extensiones_con_prefijo`], [`extensiones_de`], [`Extension`],
//! [`version_en`].

use super::ejecutables::en_path;
use super::entorno::Entorno;
use crate::compat_js::{a_minusculas, nombres_de_carpeta};
use crate::tuberia::Plataforma;
use std::path::{Path, PathBuf};

/// Un editor de la familia VS Code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Editor {
    /// Carpeta de usuario bajo el directorio personal (`.vscode`); sus extensiones viven en
    /// `<carpeta>/extensions`.
    pub carpeta: &'static str,
    /// Orden de consola que instala y quita extensiones. `None` si el editor no se maneja así (la
    /// carpeta del servidor remoto de VS Code la llena el cliente, no una orden local).
    pub orden: Option<&'static str>,
}

/// Todos los editores, en el orden en que se recorren.
pub const EDITORES: [Editor; 7] = [
    Editor {
        carpeta: ".vscode",
        orden: Some("code"),
    },
    Editor {
        carpeta: ".vscode-insiders",
        orden: Some("code-insiders"),
    },
    Editor {
        carpeta: ".vscode-oss",
        orden: Some("codium"),
    },
    Editor {
        carpeta: ".cursor",
        orden: Some("cursor"),
    },
    Editor {
        carpeta: ".windsurf",
        orden: Some("windsurf"),
    },
    Editor {
        carpeta: ".antigravity",
        orden: Some("antigravity"),
    },
    Editor {
        carpeta: ".vscode-server",
        orden: None,
    },
];

impl Editor {
    /// Carpeta `extensions` de este editor bajo `home`.
    pub fn extensiones(&self, home: &str) -> PathBuf {
        Path::new(home).join(self.carpeta).join("extensions")
    }
}

/// Una carpeta de extensión cuyo nombre declara una versión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extension {
    /// `X.Y.Z` de `<prefijo>X.Y.Z[-plataforma]`.
    pub version: String,
    /// Carpeta de la extensión (su padre es la carpeta `extensions` del editor).
    pub carpeta: PathBuf,
}

/// Versión `X.Y.Z` que EMPIEZA en `inicio` dentro de `b`: su longitud en bytes. Dueño del patrón
/// numérico; lo usan las carpetas de extensión y la salida de `claude --version`.
pub fn version_en(b: &[u8], inicio: usize) -> Option<usize> {
    let digitos = |desde: usize| b[desde..].iter().take_while(|c| c.is_ascii_digit()).count();
    let mut pos = inicio;
    for lleva_punto in [true, true, false] {
        let n = digitos(pos);
        if n == 0 {
            return None;
        }
        pos += n;
        if lleva_punto {
            if b.get(pos) != Some(&b'.') {
                return None;
            }
            pos += 1;
        }
    }
    Some(pos - inicio)
}

/// Las carpetas `extensions` de todos los editores bajo `home`, existan o no, en el orden de la
/// lista.
pub fn carpetas_de_extensiones(home: &str) -> Vec<PathBuf> {
    EDITORES.iter().map(|e| e.extensiones(home)).collect()
}

/// Los editores EN USO (su carpeta `extensions` existe) que se manejan con una orden de consola.
/// Un editor sin orden no cuenta: no hay nada que instalar ni que avisar desde aquí.
pub fn editores_en_uso(home: &str) -> Vec<Editor> {
    EDITORES
        .iter()
        .filter(|e| e.orden.is_some() && e.extensiones(home).is_dir())
        .copied()
        .collect()
}

/// Ubicaciones FIJAS de la orden de VS Code estable, por si no está en el PATH (el instalador de
/// VS Code para Windows solo lo añade al PATH si se marca esa casilla). Solo VS Code estable: del
/// resto no se conocen con certeza.
fn ubicaciones_fijas(entorno: &Entorno, editor: &Editor) -> Vec<PathBuf> {
    if editor.carpeta != ".vscode" {
        return Vec::new();
    }
    match entorno.plataforma {
        Plataforma::Windows => [
            ("LOCALAPPDATA", "Programs\\Microsoft VS Code"),
            ("ProgramFiles", "Microsoft VS Code"),
        ]
        .iter()
        .filter_map(|(variable, resto)| {
            let base = entorno.variable(variable)?;
            Some(Path::new(base).join(resto).join("bin").join("code.cmd"))
        })
        .collect(),
        Plataforma::Posix => vec![PathBuf::from(
            "/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code",
        )],
    }
}

/// La orden de consola de `editor`, si se encuentra: primero en el PATH y después en sus
/// ubicaciones fijas. `None` si no tiene orden o no está.
pub fn localizar_orden(entorno: &Entorno, editor: &Editor) -> Option<PathBuf> {
    let nombre = editor.orden?;
    en_path(entorno.plataforma, entorno.variable("PATH"), nombre).or_else(|| {
        ubicaciones_fijas(entorno, editor)
            .into_iter()
            .find(|f| f.is_file())
    })
}

/// Las carpetas de extensión de `dir` (una carpeta `extensions`) cuyo nombre, sin distinguir
/// mayúsculas, es `<prefijo>X.Y.Z[...]`. `prefijo` va en minúsculas. Un `dir` que falte o no se
/// pueda listar, o un nombre sin versión, se saltan.
pub fn extensiones_de(dir: &Path, prefijo: &str) -> Vec<Extension> {
    let Ok(nombres) = nombres_de_carpeta(dir) else {
        return Vec::new();
    };
    nombres
        .into_iter()
        .filter_map(|nombre| {
            let minus = a_minusculas(&nombre);
            let resto = minus.strip_prefix(prefijo)?;
            let n = version_en(resto.as_bytes(), 0)?;
            Some(Extension {
                version: resto[..n].to_string(),
                carpeta: dir.join(&nombre),
            })
        })
        .collect()
}

/// [`extensiones_de`] sobre todos los editores bajo `home`.
pub fn extensiones_con_prefijo(home: &str, prefijo: &str) -> Vec<Extension> {
    carpetas_de_extensiones(home)
        .iter()
        .flat_map(|dir| extensiones_de(dir, prefijo))
        .collect()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    #[cfg(windows)]
    use crate::instalador::entorno::Reloj;

    #[cfg(windows)]
    fn entorno(home: &Path, variables: &[(&str, &str)]) -> Entorno {
        Entorno {
            plataforma: Plataforma::actual(),
            home: home.to_string_lossy().into_owned(),
            cwd: String::new(),
            cwd_origen: String::new(),
            raiz: String::new(),
            variables: variables
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            reloj: Reloj::Sistema,
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            editores: super::super::extension_editor::MundoEditores::de_prueba(),
            exe_actual: String::new(),
            version: "5.0.0".into(),
        }
    }

    fn base(nombre: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("engram-edit-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Solo cuentan los editores con carpeta `extensions` Y con orden de consola.
    #[test]
    fn en_uso_es_carpeta_de_extensiones_y_orden() {
        let b = base("uso");
        for c in [".vscode", ".cursor", ".vscode-server"] {
            std::fs::create_dir_all(b.join(c).join("extensions")).unwrap();
        }
        std::fs::create_dir_all(b.join(".windsurf")).unwrap();
        let en_uso: Vec<&str> = editores_en_uso(&b.to_string_lossy())
            .iter()
            .map(|e| e.carpeta)
            .collect();
        assert_eq!(en_uso, [".vscode", ".cursor"]);
        let _ = std::fs::remove_dir_all(&b);
    }

    /// La orden se halla en el PATH; si no, VS Code estable en su ubicación fija (solo Windows aquí:
    /// la variable de entorno es lo que la fija); un editor sin ubicación fija, solo por PATH.
    #[cfg(windows)]
    #[test]
    fn la_orden_se_halla_en_el_path_o_en_la_ubicacion_fija() {
        let b = base("orden");
        let code = &EDITORES[0];
        let cursor = &EDITORES[3];
        let fija = b.join("Programs").join("Microsoft VS Code").join("bin");
        std::fs::create_dir_all(&fija).unwrap();
        std::fs::write(fija.join("code.cmd"), b"x").unwrap();
        let local = b.to_string_lossy().into_owned();
        let e = entorno(&b, &[("LOCALAPPDATA", &local)]);
        assert_eq!(localizar_orden(&e, code), Some(fija.join("code.cmd")));
        assert_eq!(localizar_orden(&e, cursor), None);
        let en_path = b.join("ruta");
        std::fs::create_dir_all(&en_path).unwrap();
        std::fs::write(en_path.join("code.cmd"), b"x").unwrap();
        let path = en_path.to_string_lossy().into_owned();
        let e = entorno(&b, &[("LOCALAPPDATA", &local), ("PATH", &path)]);
        assert_eq!(localizar_orden(&e, code), Some(en_path.join("code.cmd")));
        assert_eq!(localizar_orden(&entorno(&b, &[]), code), None);
        let _ = std::fs::remove_dir_all(&b);
    }
}
