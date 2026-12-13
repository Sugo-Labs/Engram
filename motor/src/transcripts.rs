//! Descubrimiento de transcripts JSONL del cliente (`~/.claude/projects`), porte de
//! `src/transcripts.js`.
//!
//! Ayudantes de E/S compartidos por las sondas que leen transcripts (la sonda de demanda y el
//! pulso). Complementan a [`crate::hooks::transcript`]: aquel LEE la cola de UN transcript, este
//! DESCUBRE cuáles hay; no comparten código y no se solapan. El slug y la disposición de
//! carpetas son de Claude Code; otros clientes guardan distinto y simplemente no aparecen (las
//! sondas son «lo que haya»).
//!
//! El directorio personal lo pone quien llama (como en `tuberia::ambito`): este módulo no lee el
//! entorno.
//!
//! El orden de recorrido es el de `readdirSync` ([`crate::compat_js::nombres_de_carpeta`]), que
//! solo importa entre transcripts con exactamente la misma hora de modificación. Divergencia
//! aceptada: los nombres que no son texto válido se omiten.
//!
//! Puerta pública: [`raiz_de_proyectos`], [`carpetas_de_workspace`], [`carpeta_por_slug`],
//! [`transcripts_en`], [`Transcript`].

use crate::compat_js::{a_minusculas, ms_de_instante, nombres_de_carpeta};
use crate::error::ErrorTranscripts;
use std::path::{Path, PathBuf};

/// Tope de lectura de un transcript entero (único dueño, lo comparten las sondas y los hooks que
/// lo leen completo). Una sesión larguísima mide decenas de MiB; 512 MiB deja holgura sin que un
/// fichero patológico (o uno que crece sin parar mientras se lee) agote la memoria del hook o del
/// demonio. Quien lo supera se trata como transcript ilegible, el mismo camino que un fallo de E/S.
pub const TOPE_TRANSCRIPT: u64 = 512 * 1024 * 1024;

/// Un transcript con su hora de modificación en milisegundos (con fracción, como `mtimeMs`).
#[derive(Debug, Clone, PartialEq)]
pub struct Transcript {
    /// Ruta del fichero `.jsonl`.
    pub ruta: PathBuf,
    /// Hora de modificación en ms desde la época.
    pub mtime_ms: f64,
}

/// Raíz por defecto de los workspaces de Claude Code bajo el directorio personal.
pub fn raiz_de_proyectos(home: &Path) -> PathBuf {
    home.join(".claude").join("projects")
}

/// Carpetas de workspace (un directorio por proyecto) bajo la raíz. Una raíz AUSENTE equivale a
/// «ninguna»; una raíz que existe pero no se puede listar (es un fichero, sin permisos) es un
/// error, como la excepción de `fs` de Node. Una entrada que no se puede inspeccionar se salta.
///
/// # Errors
///
/// [`ErrorTranscripts`] si la raíz existe y no se puede listar (es un fichero o faltan permisos).
pub fn carpetas_de_workspace(raiz: &Path) -> Result<Vec<PathBuf>, ErrorTranscripts> {
    if !raiz.exists() {
        return Ok(Vec::new());
    }
    let nombres = nombres_de_carpeta(raiz).map_err(|e| ErrorTranscripts {
        ruta: raiz.to_path_buf(),
        detalle: e.to_string(),
    })?;
    Ok(nombres
        .into_iter()
        .map(|n| raiz.join(n))
        .filter(|d| d.is_dir())
        .collect())
}

/// Slug de Claude Code de un directorio: todo carácter fuera de `[A-Za-z0-9-]` pasa a `-`, uno por
/// cada unidad UTF-16 y sin colapsar rachas (`C:\Users\X\repo` es `C--Users-X-repo`;
/// `D:\Años\Diseño` es `D--A-os-Dise-o`).
///
/// Único dueño de la regla: el cliente aplica `replace(/[^a-zA-Z0-9]/g, "-")` sin la bandera `u`,
/// así que espacios, acentos, `ñ`, guiones bajos y puntos se sustituyen igual y un carácter fuera
/// del plano básico (dos unidades UTF-16) deja dos guiones. Sustituir solo las barras y los
/// puntos dejaba sin encontrar los transcripts de cualquier ruta con espacios o acentos.
pub(crate) fn slug_de(cwd: &str) -> String {
    let mut slug = String::with_capacity(cwd.len());
    for c in cwd.chars() {
        if c.is_ascii_alphanumeric() || c == '-' {
            slug.push(c);
        } else {
            for _ in 0..c.len_utf16() {
                slug.push('-');
            }
        }
    }
    slug
}

/// Carpeta del proyecto actual según el slug de Claude Code, o `None` si no existe. Se prueban
/// las dos capitalizaciones de la primera letra (la letra de unidad de Windows aparece en
/// mayúscula o en minúscula según el cliente que creó la carpeta).
pub fn carpeta_por_slug(raiz: &Path, cwd: &str) -> Option<PathBuf> {
    let slug = slug_de(cwd);
    let mut chars = slug.chars();
    // `charAt(0).toLowerCase()` actúa sobre UNA unidad UTF-16: un carácter fuera del plano
    // básico queda intacto (la mitad alta de su pareja no tiene minúscula).
    let con_minuscula = match chars.next() {
        Some(c) if c.len_utf16() == 1 => {
            format!("{}{}", a_minusculas(&c.to_string()), chars.as_str())
        }
        _ => slug.clone(),
    };
    for candidato in [slug, con_minuscula] {
        // `path.join(raiz, '')` es la propia raíz, sin separador final.
        let dir = if candidato.is_empty() {
            raiz.to_path_buf()
        } else {
            raiz.join(&candidato)
        };
        if dir.exists() {
            return Some(dir);
        }
    }
    None
}

/// Transcripts de primer nivel de un workspace dentro de la ventana temporal, del más reciente
/// al más antiguo. Solo el nivel raíz: los subdirectorios (subagentes, flujos) son cadenas
/// laterales que no ocupan la ventana principal.
///
/// `desde_ms`: solo transcripts con hora de modificación igual o posterior. Una carpeta ilegible
/// o un fichero que no se puede inspeccionar es un error (Node lanzaba la excepción de `fs`).
///
/// # Errors
///
/// [`ErrorTranscripts`] si la carpeta o un fichero no se pueden inspeccionar (Node lanzaba la
/// excepción de `fs`).
pub fn transcripts_en(dir: &Path, desde_ms: f64) -> Result<Vec<Transcript>, ErrorTranscripts> {
    let fallo = |ruta: &Path, e: std::io::Error| ErrorTranscripts {
        ruta: ruta.to_path_buf(),
        detalle: e.to_string(),
    };
    let nombres = nombres_de_carpeta(dir).map_err(|e| fallo(dir, e))?;
    let mut salida = Vec::new();
    for nombre in nombres.into_iter().filter(|n| n.ends_with(".jsonl")) {
        let ruta = dir.join(nombre);
        let meta = std::fs::metadata(&ruta).map_err(|e| fallo(&ruta, e))?;
        let mtime_ms = meta
            .modified()
            .map(ms_de_instante)
            .map_err(|e| fallo(&ruta, e))?;
        if mtime_ms >= desde_ms {
            salida.push(Transcript { ruta, mtime_ms });
        }
    }
    // `sort((a, b) => b.mtime - a.mtime)`: estable, el más reciente primero.
    salida.sort_by(|a, b| {
        b.mtime_ms
            .partial_cmp(&a.mtime_ms)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(salida)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_slug_cambia_separadores_y_puntos() {
        assert_eq!(slug_de(r"C:\Users\X\repo.v2"), "C--Users-X-repo-v2");
        assert_eq!(slug_de("/home/u/p"), "-home-u-p");
    }

    #[test]
    fn el_slug_sustituye_todo_lo_que_no_es_alfanumerico_o_guion() {
        // Carpeta real de Claude Code: cada carácter fuera del conjunto, un guion, sin colapsar.
        assert_eq!(
            slug_de(r"D:\Mis documentos\Años\Diseño técnico\NOTAS DE CAMPO"),
            "D--Mis-documentos-A-os-Dise-o-t-cnico-NOTAS-DE-CAMPO"
        );
        assert_eq!(slug_de("/h/año_nuevo.v2"), "-h-a-o-nuevo-v2");
        assert_eq!(slug_de("a-b c"), "a-b-c");
        // Fuera del plano básico: dos unidades UTF-16, dos guiones.
        assert_eq!(slug_de("p\u{1F3B5}q"), "p--q");
    }

    #[test]
    fn la_raiz_cuelga_del_directorio_personal() {
        let r = raiz_de_proyectos(Path::new("/h"));
        assert!(r.ends_with(Path::new(".claude").join("projects")));
    }

    #[test]
    fn una_raiz_ausente_no_tiene_workspaces() {
        assert_eq!(
            carpetas_de_workspace(Path::new("/no/existe/de/verdad")),
            Ok(Vec::new())
        );
    }
}
