//! Extensión de VS Code de SUGO Engram anterior a la 5.0: dueño ÚNICO de detectarla y de decir
//! qué hacer con ella.
//!
//! Causa raíz de que exista: la extensión de la 4.x es de arquitectura Node (importa el cliente de
//! su `src/daemon/` y vive de la instalación de Node), así que deja de funcionar al pasar a la 5.0,
//! y ni el instalador, ni el relevo, ni el diagnóstico la mencionaban: quien venía de la 4.x se
//! quedaba con una extensión rota sin ninguna pista. La de la 5.0 es una VSIX por plataforma con
//! la versión del motor.
//!
//! Por editor se mira la versión MÁS ALTA (VS Code deja las carpetas viejas al actualizar, y si
//! convive una 5.x manda ella): solo si esa es anterior a la 5.0 hay aviso.
//!
//! Puerta pública: [`obsoletas`], [`Obsoleta`], [`aviso`].

use super::editores::extensiones_con_prefijo;
use crate::actualizador::Version;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Prefijo (en minúsculas) de la carpeta de la extensión de Engram.
const PREFIJO: &str = "sugo-labs.sugo-engram-";

/// Primera versión de la extensión que habla con el motor Rust. Cualquier anterior es de la
/// arquitectura Node y no funciona con la 5.0.
const PRIMERA_COMPATIBLE: Version = Version::nueva(5, 0, 0);

/// Una extensión de la 4.x que sigue siendo la más reciente de su editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Obsoleta {
    /// Versión que declara su carpeta.
    pub version: String,
    /// Su carpeta.
    pub carpeta: PathBuf,
}

/// Las extensiones de Engram anteriores a la 5.0 que son la más reciente de su editor, bajo `home`.
/// Una versión ilegible (ceros a la izquierda, desbordes) se ignora: no es una extensión que se
/// pueda situar.
pub fn obsoletas(home: &str) -> Vec<Obsoleta> {
    let mut mejor_por_editor: BTreeMap<PathBuf, (Version, String, PathBuf)> = BTreeMap::new();
    for e in extensiones_con_prefijo(home, PREFIJO) {
        let Ok(version) = Version::leer(&e.version) else {
            continue;
        };
        let editor = e
            .carpeta
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        let actual = mejor_por_editor.get(&editor);
        if actual.is_none_or(|(v, _, _)| version > *v) {
            mejor_por_editor.insert(editor, (version, e.version, e.carpeta));
        }
    }
    mejor_por_editor
        .into_values()
        .filter(|(v, _, _)| *v < PRIMERA_COMPATIBLE)
        .map(|(_, version, carpeta)| Obsoleta { version, carpeta })
        .collect()
}

/// Texto del aviso para `lista` (no vacía), con lo que de verdad hace `engram actualizar
/// --extension`: descargar la VSIX verificada y decir dónde queda.
pub fn aviso(lista: &[Obsoleta]) -> String {
    let donde: Vec<String> = lista
        .iter()
        .map(|o| format!("{} (v{})", o.carpeta.display(), o.version))
        .collect();
    format!(
        "la extensión de SUGO Engram de la 4.x sigue instalada en {} y no funciona con la 5.0: cámbiala por la de la 5.0 (`engram actualizar --extension` descarga la VSIX verificada y te dice dónde queda; después `code --install-extension <ruta de la VSIX>`, o instala la VSIX de la página de Releases)",
        donde.join("; ")
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Perfil falso en una carpeta temporal: nunca el `~` real.
    fn perfil(nombre: &str, carpetas: &[&str]) -> (PathBuf, String) {
        let base =
            std::env::temp_dir().join(format!("engram-extobs-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for c in carpetas {
            std::fs::create_dir_all(base.join(c)).unwrap();
        }
        let home = base.to_string_lossy().into_owned();
        (base, home)
    }

    fn versiones(home: &str) -> Vec<String> {
        obsoletas(home).into_iter().map(|o| o.version).collect()
    }

    #[test]
    fn sin_carpetas_no_hay_nada() {
        let (b, h) = perfil("vacio", &[]);
        assert!(obsoletas(&h).is_empty());
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn solo_la_de_la_4x_avisa_y_la_5_0_no() {
        let (b, h) = perfil("sola", &[".vscode/extensions/sugo-labs.sugo-engram-0.9.1"]);
        assert_eq!(versiones(&h), ["0.9.1"]);
        assert!(aviso(&obsoletas(&h)).contains("engram actualizar --extension"));
        let (b2, h2) = perfil(
            "nueva",
            &[".vscode/extensions/sugo-labs.sugo-engram-5.0.0-win32-x64"],
        );
        assert!(obsoletas(&h2).is_empty());
        let _ = std::fs::remove_dir_all(&b);
        let _ = std::fs::remove_dir_all(&b2);
    }

    /// Convivencia tras actualizar: manda la más alta, aunque la vieja siga en disco.
    #[test]
    fn la_vieja_junto_a_la_5_0_no_avisa() {
        let (b, h) = perfil(
            "conviven",
            &[
                ".vscode/extensions/sugo-labs.sugo-engram-0.9.1",
                ".vscode/extensions/SUGO-Labs.SUGO-Engram-5.0.0",
            ],
        );
        assert!(obsoletas(&h).is_empty());
        let _ = std::fs::remove_dir_all(&b);
    }

    /// Cada editor se juzga por separado: la 5.0 de uno no tapa la 4.x de otro.
    #[test]
    fn cada_editor_se_juzga_por_separado() {
        let (b, h) = perfil(
            "editores",
            &[
                ".vscode/extensions/sugo-labs.sugo-engram-5.0.0",
                ".cursor/extensions/sugo-labs.sugo-engram-0.9.1",
            ],
        );
        assert_eq!(versiones(&h), ["0.9.1"]);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn nombres_raros_o_sin_version_se_ignoran() {
        let (b, h) = perfil(
            "raros",
            &[
                ".vscode/extensions/sugo-labs.sugo-engram-",
                ".vscode/extensions/sugo-labs.sugo-engram-extra",
                ".vscode/extensions/sugo-labs.sugo-engram-01.2.3",
                ".vscode/extensions/sugo-labs.sugo-engram-1.2",
                ".vscode/extensions/otra.cosa-0.1.0",
            ],
        );
        assert!(obsoletas(&h).is_empty());
        let _ = std::fs::remove_dir_all(&b);
    }
}
