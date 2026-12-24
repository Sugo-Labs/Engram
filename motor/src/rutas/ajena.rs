//! Rutas que manda OTRO proceso (la extensión, un hook, el cliente MCP): entrada no fiable. Dueño
//! único de qué se acepta, qué no se debe ir a mirar al disco y cómo se listan sus subcarpetas con
//! tope.
//!
//! Puerta pública: [`carpeta_ajena`], [`es_ruta_de_red`], [`subcarpetas`], [`Subcarpetas`],
//! [`subcarpetas_del_proyecto`] y [`MAX_CARACTERES_RUTA`].

use std::path::Path;

/// Máximo de caracteres de una ruta; una más larga se ignora.
pub const MAX_CARACTERES_RUTA: usize = 1024;

/// La carpeta que dice otro proceso, si vale: absoluta (una relativa se resolvería contra el
/// directorio de ESTE proceso, que no es el de quien la manda), de largo acotado y sin caracteres de
/// control. `None` si no: quien la recibe sigue como si no la supiera.
pub fn carpeta_ajena(ruta: &str) -> Option<&str> {
    let vale = Path::new(ruta).is_absolute()
        && ruta.chars().count() <= MAX_CARACTERES_RUTA
        && !ruta.contains(char::is_control);
    vale.then_some(ruta)
}

/// `true` si la ruta es de red o de dispositivo: UNC (`\\servidor\recurso`, `//servidor/recurso`)
/// y las formas `\\?\UNC\…` y `\\.\…`.
///
/// PORQUÉ: `read_dir` sobre una ruta UNC hace que, en Windows, el demonio abra una conexión SMB
/// saliente hacia el servidor que diga quien llama (fuga de credenciales NTLM y sondeo de red). Se
/// decide por la forma textual de la ruta, sin tocar el sistema de ficheros, y en todas las
/// plataformas para que el criterio no dependa de dónde corra el demonio. Una unidad con letra
/// (`C:\…`, también una de red montada) y su forma de ruta larga `\\?\C:\…` son locales para el
/// sistema operativo y siguen valiendo.
pub fn es_ruta_de_red(ruta: &str) -> bool {
    let normal = ruta.replace('/', "\\");
    let Some(resto) = normal.strip_prefix("\\\\") else {
        return false;
    };
    // Único prefijo de doble barra permitido: `\\?\` seguido de una unidad con letra.
    let Some(tras_interrogante) = resto.strip_prefix("?\\") else {
        return true;
    };
    let mut c = tras_interrogante.chars();
    !(c.next().is_some_and(|l| l.is_ascii_alphabetic()) && c.next() == Some(':'))
}

/// Lo que devuelve [`subcarpetas`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Subcarpetas {
    /// Nombres de las carpetas directas, en el orden del sistema de ficheros.
    pub nombres: Vec<String>,
    /// El listado se cortó en el tope: puede faltar alguna.
    pub truncado: bool,
}

/// Las carpetas que cuelgan DIRECTAMENTE de `carpeta`, leyendo como mucho `max_entradas` entradas.
/// Una carpeta inexistente o ilegible no tiene ninguna. `file_type` no sigue enlaces: un enlace
/// simbólico a una carpeta no cuenta.
pub fn subcarpetas(carpeta: &Path, max_entradas: usize) -> Subcarpetas {
    let mut salida = Subcarpetas::default();
    let Ok(lectura) = std::fs::read_dir(carpeta) else {
        return salida;
    };
    for (leidas, entrada) in lectura.enumerate() {
        if leidas == max_entradas {
            salida.truncado = true;
            break;
        }
        let Ok(entrada) = entrada else { continue };
        if entrada.file_type().is_ok_and(|t| t.is_dir()) {
            salida
                .nombres
                .push(entrada.file_name().to_string_lossy().into_owned());
        }
    }
    salida
}

/// Las carpetas de un proyecto abierto en `carpeta`: las directas y, si una de ellas es el mismo
/// proyecto (`es_el_mismo`), también las suyas, porque es transparente. Un solo nivel más y como
/// mucho una así (la menor por nombre, para no depender del orden del disco). `listar` pone los
/// topes y no sigue enlaces.
pub fn subcarpetas_del_proyecto(
    carpeta: &Path,
    mut listar: impl FnMut(&Path) -> Vec<String>,
    es_el_mismo: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut nombres = listar(carpeta);
    let gemela = nombres
        .iter()
        .filter(|n| es_el_mismo(n))
        .min()
        .map(|n| carpeta.join(n));
    if let Some(gemela) = gemela {
        nombres.extend(listar(&gemela));
    }
    nombres
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn solo_vale_una_carpeta_absoluta_acotada_y_sin_controles() {
        let base = if cfg!(windows) { r"C:\x" } else { "/x" };
        assert_eq!(carpeta_ajena(base), Some(base));
        let justa = format!("{base}{}", "a".repeat(MAX_CARACTERES_RUTA - base.len()));
        assert!(carpeta_ajena(&justa).is_some());
        for mala in [
            String::new(),
            "relativa/x".to_owned(),
            format!("{justa}a"),
            format!("{base}\n## orden"),
        ] {
            assert_eq!(carpeta_ajena(&mala), None, "{mala:?}");
        }
    }
}

#[cfg(test)]
mod pruebas_de_transparencia {
    use super::subcarpetas_del_proyecto;
    use std::path::Path;

    #[test]
    fn solo_una_subcarpeta_del_mismo_proyecto_aporta_las_suyas() {
        let listar = |c: &Path| -> Vec<String> {
            let hijas: &[&str] = match c.file_name().and_then(|n| n.to_str()) {
                Some("raiz") => &["zeta", "gemela", "copia", "suelta"],
                Some("copia") => &["de-copia"],
                Some("gemela") => &["de-gemela"],
                _ => &["nunca"],
            };
            hijas.iter().map(|h| (*h).to_owned()).collect()
        };
        let todas =
            subcarpetas_del_proyecto(Path::new("raiz"), listar, |n| n == "gemela" || n == "copia");
        assert_eq!(todas, ["zeta", "gemela", "copia", "suelta", "de-copia"]);
        let ninguna = subcarpetas_del_proyecto(Path::new("raiz"), listar, |_| false);
        assert_eq!(ninguna.len(), 4);
    }
}
