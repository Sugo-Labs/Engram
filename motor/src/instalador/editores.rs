//! Carpetas de extensiones de los editores de la familia VS Code: dueño ÚNICO de la lista de
//! editores y del recorrido de sus extensiones.
//!
//! Por qué un módulo propio: tres preguntas distintas miran las mismas carpetas (¿dónde está el
//! ejecutable de Claude Code que trae su extensión?, ¿hay herramientas de Antigravity?, ¿queda una
//! extensión de Engram de la 4.x?) y cada una recorría `~/.vscode/extensions` por su cuenta, así
//! que añadir un editor obligaba a tocar varias listas. Quien necesite una extensión se la pide
//! aquí.
//!
//! Puerta pública: [`carpetas_de_extensiones`], [`extensiones_con_prefijo`], [`Extension`],
//! [`version_en`].

use crate::compat_js::{a_minusculas, nombres_de_carpeta};
use std::path::{Path, PathBuf};

/// Carpetas de usuario de los editores de la familia VS Code que guardan extensiones en
/// `<carpeta>/extensions`.
const CARPETAS_DE_EDITOR: [&str; 6] = [
    ".vscode",
    ".vscode-insiders",
    ".vscode-oss",
    ".cursor",
    ".windsurf",
    ".vscode-server",
];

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

/// Las carpetas `extensions` de todos los editores de la familia bajo `home`, existan o no, en el
/// orden de la lista.
pub fn carpetas_de_extensiones(home: &str) -> Vec<PathBuf> {
    CARPETAS_DE_EDITOR
        .iter()
        .map(|editor| Path::new(home).join(editor).join("extensions"))
        .collect()
}

/// Todas las carpetas de extensión cuyo nombre (sin distinguir mayúsculas) es
/// `<prefijo>X.Y.Z[...]`, de todos los editores. `prefijo` va en minúsculas. Una carpeta de editor
/// que falte o no se pueda listar se salta (la mayoría de las máquinas no tienen la mayoría de los
/// editores); un nombre sin versión, también.
pub fn extensiones_con_prefijo(home: &str, prefijo: &str) -> Vec<Extension> {
    let mut salida = Vec::new();
    for dir in carpetas_de_extensiones(home) {
        let Ok(nombres) = nombres_de_carpeta(&dir) else {
            continue;
        };
        for nombre in nombres {
            let minus = a_minusculas(&nombre);
            let Some(resto) = minus.strip_prefix(prefijo) else {
                continue;
            };
            let Some(n) = version_en(resto.as_bytes(), 0) else {
                continue;
            };
            salida.push(Extension {
                version: resto[..n].to_string(),
                carpeta: dir.join(&nombre),
            });
        }
    }
    salida
}
