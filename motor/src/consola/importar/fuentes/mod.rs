//! De dónde salen las memorias a importar, troceado por formato: `json` (array de pares
//! atómicos), `markdown` (un `.md` o una carpeta con frontmatter) y `claude` (el
//! descubrimiento de las carpetas `memory/` de Claude Code), más el `yaml` mínimo del
//! frontmatter. Cada formato devuelve las candidatas como objetos JSON conservando TODAS sus
//! claves, porque el informe `--json` las enseña tal cual vienen.
//!
//! Puerta pública: [`Fuente`], [`recolectar`], [`ErrorFuente`].

mod claude;
mod json;
mod markdown;
mod yaml;

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::instalador::estilo_ruta::resolver;
use crate::json::Objeto;
use crate::lectura_acotada::leer_acotado;
use crate::tuberia::Plataforma;

/// Tope por fichero de origen (único dueño, lo usan el JSON y cada `.md`): 16 MiB sobran para un
/// volcado de memorias y un fichero ajeno enorme no debe cargarse entero en memoria (entrada no
/// fiable). Pasado el tope es un error de uso, no un recorte silencioso del contenido.
pub(super) const TOPE_FICHERO: u64 = 16 * 1024 * 1024;

/// Tope de candidatas por importación: la orden no corre en el camino caliente y cada candidata
/// termina embebida, así que una carpeta o JSON con más de esto es un error, no un trabajo de horas
/// que agota la memoria.
pub(super) const MAX_CANDIDATAS: usize = 100_000;

/// Lee un fichero de origen con [`TOPE_FICHERO`]; `Err` ya traducido a la forma de error que usan
/// los formatos (`como_error`: uso o ejecución).
pub(super) fn leer_fuente(
    ruta: &Path,
    como_error: fn(String) -> ErrorFuente,
    prefijo: &str,
) -> Result<Vec<u8>, ErrorFuente> {
    leer_acotado(ruta, TOPE_FICHERO).map_err(|e| como_error(format!("{prefijo}{e}")))
}

/// Error si `n` candidatas superan [`MAX_CANDIDATAS`].
pub(super) fn comprobar_cantidad(n: usize) -> Result<(), ErrorFuente> {
    if n > MAX_CANDIDATAS {
        return Err(ErrorFuente::uso(format!(
            "error: demasiadas candidatas ({n}); el máximo por importación es {MAX_CANDIDATAS}"
        )));
    }
    Ok(())
}

/// La fuente pedida.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fuente {
    /// `~/.claude/projects/*/memory/*.md`.
    Claude,
    /// Un `.md` suelto o una carpeta de `.md`, con la ruta tal como la dio quien llama.
    Markdown(String),
    /// Un JSON con un array de pares, con la ruta tal como la dio quien llama.
    Json(String),
}

impl Fuente {
    /// El nombre de la fuente en el informe y en `generated_by_client` (`claude`, `md`, `json`).
    pub fn etiqueta(&self) -> &'static str {
        match self {
            Fuente::Claude => "claude",
            Fuente::Markdown(_) => "md",
            Fuente::Json(_) => "json",
        }
    }

    /// La ruta que dio quien llama, si la fuente la lleva.
    pub fn ruta(&self) -> Option<&str> {
        match self {
            Fuente::Claude => None,
            Fuente::Markdown(r) | Fuente::Json(r) => Some(r),
        }
    }
}

/// Un fallo al recolectar: su código de salida (2 uso, 3 ejecución) y el mensaje de stderr.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorFuente {
    /// Código de salida: 2 uso, 3 ejecución.
    pub codigo: i32,
    /// Mensaje para stderr.
    pub mensaje: String,
}

impl ErrorFuente {
    /// Error de uso (ruta que no existe, JSON inválido): código 2.
    pub fn uso(mensaje: String) -> Self {
        Self { codigo: 2, mensaje }
    }

    /// Error de ejecución (fichero ilegible, frontmatter imposible): código 3.
    pub fn ejecucion(mensaje: String) -> Self {
        Self {
            codigo: 3,
            mensaje: format!("error: {mensaje}"),
        }
    }
}

/// `path.resolve(ruta)`.
fn absoluta(ruta: &str) -> String {
    let cwd = std::env::current_dir()
        .map(|c| c.display().to_string())
        .unwrap_or_default();
    resolver(Plataforma::actual(), &cwd, ruta)
}

/// Recolecta las candidatas de `fuente`. `hogar` es el directorio personal (para `Claude`) y los
/// avisos que no impiden seguir van por `err`.
///
/// # Errors
/// [`ErrorFuente`] con el código de salida que corresponde.
pub fn recolectar(
    fuente: &Fuente,
    hogar: Option<&Path>,
    err: &mut dyn Write,
) -> Result<Vec<Objeto>, ErrorFuente> {
    match fuente {
        Fuente::Claude => claude::recolectar(hogar, err),
        Fuente::Markdown(ruta) => {
            let abs = PathBuf::from(absoluta(ruta));
            if !abs.exists() {
                return Err(ErrorFuente::uso(format!(
                    "error: ruta no existe: {}",
                    abs.display()
                )));
            }
            if abs.is_dir() {
                markdown::de_carpeta(&abs, None)
            } else {
                markdown::de_fichero(&abs)
            }
        }
        Fuente::Json(ruta) => {
            let abs = PathBuf::from(absoluta(ruta));
            if !abs.exists() {
                return Err(ErrorFuente::uso(format!(
                    "error: archivo no existe: {}",
                    abs.display()
                )));
            }
            json::de_fichero(&abs)
        }
    }
}
