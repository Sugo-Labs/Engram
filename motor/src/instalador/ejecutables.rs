//! Buscar un programa en el PATH: dueño ÚNICO de esa búsqueda.
//!
//! Por qué un módulo propio: encontrar `claude` y encontrar la orden de consola de un editor
//! (`code`, `cursor`...) es la misma pregunta («¿hay un `<nombre>` ejecutable en alguna carpeta del
//! PATH?»), con la misma peculiaridad de Windows (los lanzadores de npm y de los editores son
//! `.cmd`). Se hace aquí, sin lanzar nada: solo consulta el disco.
//!
//! Puerta pública: [`en_path`].

use crate::tuberia::Plataforma;
use std::path::{Path, PathBuf};

/// Extensiones que en Windows convierten `nombre` en un ejecutable lanzable por nombre.
const EXTENSIONES_WINDOWS: [&str; 4] = ["exe", "cmd", "bat", "com"];

/// El fichero de `nombre` (sin extensión) que se lanzaría desde una carpeta del PATH, si lo hay.
/// `path` es el valor de la variable `PATH`. Gana la primera carpeta que lo tiene; en Windows,
/// dentro de una carpeta, la primera extensión de [`EXTENSIONES_WINDOWS`] que exista.
pub fn en_path(plataforma: Plataforma, path: Option<&str>, nombre: &str) -> Option<PathBuf> {
    let separador = match plataforma {
        Plataforma::Windows => ';',
        Plataforma::Posix => ':',
    };
    path?
        .split(separador)
        .map(|d| d.trim().trim_matches('"'))
        .filter(|d| !d.is_empty())
        .find_map(|d| candidato_en(plataforma, Path::new(d), nombre))
}

/// El fichero de `nombre` dentro de `carpeta` con la forma de ejecutable de la plataforma.
fn candidato_en(plataforma: Plataforma, carpeta: &Path, nombre: &str) -> Option<PathBuf> {
    match plataforma {
        Plataforma::Windows => EXTENSIONES_WINDOWS
            .iter()
            .map(|e| carpeta.join(format!("{nombre}.{e}")))
            .find(|f| f.is_file()),
        Plataforma::Posix => Some(carpeta.join(nombre)).filter(|f| f.is_file()),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn encuentra_en_la_primera_carpeta_que_lo_tiene_y_salta_lo_que_no_existe() {
        let base = std::env::temp_dir().join(format!("engram-exe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (a, b) = (base.join("a"), base.join("b"));
        std::fs::create_dir_all(&a).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let plataforma = Plataforma::actual();
        let nombre = if cfg!(windows) { "ed.cmd" } else { "ed" };
        std::fs::write(b.join(nombre), b"x").unwrap();
        let sep = if cfg!(windows) { ";" } else { ":" };
        let path = format!(
            "{sep}\"{}\"{sep}{}{sep}/no/existe",
            a.display(),
            b.display()
        );
        assert_eq!(en_path(plataforma, Some(&path), "ed"), Some(b.join(nombre)));
        assert_eq!(en_path(plataforma, Some(&path), "otro"), None);
        assert_eq!(en_path(plataforma, None, "ed"), None);
        let _ = std::fs::remove_dir_all(&base);
    }
}
