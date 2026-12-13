//! El descubrimiento de `--desde-claude` (`collectFromClaude` de `bin/import.js`): recorre
//! `<hogar>/.claude/projects/*/memory/*.md` con el parser de [`super::markdown`], sin `MEMORY.md`
//! (el índice, que no es una memoria). Cada candidata lleva el proyecto del que sale.

use std::io::Write;
use std::path::Path;

use super::markdown;
use super::ErrorFuente;
use crate::compat_js::nombres_de_carpeta;
use crate::json::Objeto;

/// Recolecta las candidatas de todos los proyectos de Claude del usuario. Sin carpeta de
/// proyectos no es un error: se avisa por `err` y no hay candidatas.
pub(super) fn recolectar(
    hogar: Option<&Path>,
    err: &mut dyn Write,
) -> Result<Vec<Objeto>, ErrorFuente> {
    let raiz = hogar.map(|h| h.join(".claude").join("projects"));
    let Some(raiz) = raiz.filter(|r| r.exists()) else {
        let donde = hogar.map_or_else(
            || "~/.claude/projects".to_owned(),
            |h| h.join(".claude").join("projects").display().to_string(),
        );
        let _ = writeln!(
            err,
            "[import] aviso: {donde} no existe — ningún corpus Claude detectado en este usuario"
        );
        return Ok(Vec::new());
    };
    let mut candidatas = Vec::new();
    let proyectos = nombres_de_carpeta(&raiz).map_err(|e| ErrorFuente::ejecucion(e.to_string()))?;
    for proyecto in proyectos {
        if !raiz.join(&proyecto).is_dir() {
            continue;
        }
        let memoria = raiz.join(&proyecto).join("memory");
        if !memoria.exists() {
            continue;
        }
        candidatas.extend(markdown::de_carpeta(&memoria, Some(&proyecto))?);
        super::comprobar_cantidad(candidatas.len())?;
    }
    Ok(candidatas)
}
