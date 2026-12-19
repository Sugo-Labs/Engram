//! Buscar un programa en el PATH: dueño ÚNICO de esa búsqueda.
//!
//! Por qué un módulo propio: encontrar `claude` y encontrar la orden de consola de un editor
//! (`code`, `cursor`...) es la misma pregunta («¿hay un `<nombre>` ejecutable en alguna carpeta del
//! PATH?»), con la misma peculiaridad de Windows (los lanzadores de npm y de los editores son
//! `.cmd`). Se hace aquí, sin lanzar nada: solo consulta el disco.
//!
//! La búsqueda devuelve la RUTA COMPLETA y quien lanza la usa tal cual: nunca se lanza un programa
//! por su nombre desnudo. Causa raíz (10): `claude` se lanzaba por nombre a través de `cmd`, y `cmd`
//! busca primero en la carpeta actual; ejecutar el instalador desde un repositorio con un
//! `claude.cmd` ejecutaba ese fichero. Por lo mismo, una entrada relativa del PATH (`.`, `bin`,
//! `\x` sin unidad) no cuenta: depende de la carpeta actual.
//!
//! Puerta pública: [`en_path`], y [`es_absoluta`] para el resto del instalador (quien lee rutas
//! guardadas y no debe resolverlas contra la carpeta de trabajo).

use crate::tuberia::Plataforma;
use std::path::{Path, PathBuf};

/// Extensiones que en Windows convierten `nombre` en un ejecutable que se sabe lanzar, en el orden
/// de `PATHEXT` por defecto. Una de `PATHEXT` que no esté aquí (`.js`, `.vbs`...) no se usa: se
/// lanzaría por asociación de ficheros, no como programa.
const EXTENSIONES_WINDOWS: [&str; 4] = ["com", "exe", "bat", "cmd"];

/// El fichero de `nombre` (sin extensión) que se lanzaría desde una carpeta del PATH, si lo hay,
/// como ruta completa. `path` es el valor de la variable `PATH` y `pathext` el de `PATHEXT` (solo
/// Windows; sin ella, el orden por defecto). Gana la primera carpeta ABSOLUTA que lo tiene; en
/// Windows, dentro de una carpeta, la primera extensión de `PATHEXT` que se sepa lanzar y exista.
pub fn en_path(
    plataforma: Plataforma,
    path: Option<&str>,
    pathext: Option<&str>,
    nombre: &str,
) -> Option<PathBuf> {
    let separador = match plataforma {
        Plataforma::Windows => ';',
        Plataforma::Posix => ':',
    };
    let extensiones = extensiones(pathext);
    path?
        .split(separador)
        .map(|d| d.trim().trim_matches('"'))
        .filter(|d| es_absoluta(plataforma, d))
        .find_map(|d| candidato_en(plataforma, Path::new(d), nombre, &extensiones))
}

/// ¿Es `carpeta` una ruta absoluta en `plataforma`? Se decide por el texto y la plataforma de
/// DESTINO (no la del proceso): en Windows, con unidad (`C:\`) o UNC (`\\servidor\`); `\x` sin
/// unidad depende de la unidad actual y no cuenta.
pub(super) fn es_absoluta(plataforma: Plataforma, carpeta: &str) -> bool {
    match plataforma {
        Plataforma::Windows => {
            let b = carpeta.as_bytes();
            let con_unidad = b.len() >= 3
                && b[0].is_ascii_alphabetic()
                && b[1] == b':'
                && (b[2] == b'\\' || b[2] == b'/');
            con_unidad || carpeta.starts_with("\\\\") || carpeta.starts_with("//")
        }
        Plataforma::Posix => carpeta.starts_with('/'),
    }
}

/// Las extensiones de `PATHEXT` que se saben lanzar, en su orden; sin ninguna válida, las de
/// [`EXTENSIONES_WINDOWS`].
fn extensiones(pathext: Option<&str>) -> Vec<String> {
    let de_la_variable: Vec<String> = pathext
        .unwrap_or_default()
        .split(';')
        .map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|e| EXTENSIONES_WINDOWS.contains(&e.as_str()))
        .collect();
    if de_la_variable.is_empty() {
        EXTENSIONES_WINDOWS
            .iter()
            .map(|e| (*e).to_string())
            .collect()
    } else {
        de_la_variable
    }
}

/// El fichero de `nombre` dentro de `carpeta` con la forma de ejecutable de la plataforma.
fn candidato_en(
    plataforma: Plataforma,
    carpeta: &Path,
    nombre: &str,
    extensiones: &[String],
) -> Option<PathBuf> {
    match plataforma {
        Plataforma::Windows => extensiones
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
        assert_eq!(
            en_path(plataforma, Some(&path), None, "ed"),
            Some(b.join(nombre))
        );
        assert_eq!(en_path(plataforma, Some(&path), None, "otro"), None);
        assert_eq!(en_path(plataforma, None, None, "ed"), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// 10: las entradas relativas no cuentan, por el texto y la plataforma de destino.
    #[test]
    fn solo_cuentan_las_carpetas_absolutas() {
        let w = |c: &str| es_absoluta(Plataforma::Windows, c);
        assert!(w(r"C:\x") && w("c:/x") && w(r"\\srv\comun\x"));
        assert!(!w(".") && !w("bin") && !w(r"\x") && !w("C:x") && !w(""));
        let p = |c: &str| es_absoluta(Plataforma::Posix, c);
        assert!(p("/usr/bin") && !p(".") && !p("bin") && !p(""));
    }

    /// `PATHEXT` manda en el orden y una extensión que no se sabe lanzar no se usa.
    #[test]
    fn pathext_ordena_y_filtra() {
        assert_eq!(extensiones(Some(".JS;.CMD;.EXE")), ["cmd", "exe"]);
        assert_eq!(extensiones(Some(".VBS")), EXTENSIONES_WINDOWS);
        assert_eq!(extensiones(None), EXTENSIONES_WINDOWS);
    }

    /// 10: una carpeta del PATH escrita sin unidad (`\Users\...`) apunta a un cebo que existe en la
    /// unidad actual; antes se encontraba, ahora se salta. Solo si el temporal está en la unidad de
    /// la carpeta actual (si no, la ruta sin unidad no llevaría al cebo y no probaría nada).
    #[cfg(windows)]
    #[test]
    fn una_carpeta_sin_unidad_no_se_usa_aunque_lleve_al_programa() {
        let base = std::env::temp_dir().join(format!("engram-exe-rel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("zz-engram-cebo.cmd"), b"x").unwrap();
        let texto = base.to_string_lossy().into_owned();
        let actual = std::env::current_dir()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if texto.get(..2).map(str::to_ascii_lowercase)
            == actual.get(..2).map(str::to_ascii_lowercase)
        {
            let sin_unidad = &texto[2..];
            assert!(Path::new(sin_unidad).join("zz-engram-cebo.cmd").is_file());
            assert_eq!(
                en_path(
                    Plataforma::Windows,
                    Some(sin_unidad),
                    None,
                    "zz-engram-cebo"
                ),
                None
            );
            assert_eq!(
                en_path(Plataforma::Windows, Some(&texto), None, "zz-engram-cebo"),
                Some(base.join("zz-engram-cebo.cmd"))
            );
        }
        let _ = std::fs::remove_dir_all(&base);
    }
}
