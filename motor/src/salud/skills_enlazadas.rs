//! Skills de proyectos que se ven en todos los demás: enlaces de `~/.claude/skills` a la carpeta de
//! skills de un proyecto.
//!
//! Por qué: `engram instalar` enlazaba las skills de la carpeta desde la que se lanzaba, y Claude
//! Code sigue ofreciendo esas instrucciones en cualquier proyecto. Ya no lo hace, pero los enlaces
//! que dejó siguen ahí y nada los enseña. No se borran: un enlace igual puede haberlo puesto el
//! usuario. Qué enlaces son esos lo decide el instalador ([`enlaces_a_proyectos`]).
//!
//! Puerta pública (del módulo padre): `skills_enlazadas`.

use super::informe::{Estado, Informe};
use super::mundo::Mundo;
use crate::instalador::skills::enlaces_a_proyectos;

/// Una línea de aviso si hay enlaces a skills de proyectos; si no, nada.
pub(super) fn skills_enlazadas(mundo: &Mundo, informe: &mut Informe) {
    let Some(hogar) = &mundo.hogar else {
        return;
    };
    let enlaces: Vec<String> = enlaces_a_proyectos(hogar)
        .iter()
        .map(|e| format!("«{}» (de {})", e.nombre, e.proyecto.display()))
        .collect();
    if enlaces.is_empty() {
        return;
    }
    // Sin remedio ejecutable: quitar un enlace que quizá puso el usuario lo decide él.
    informe.anadir(
        "skills_de_proyectos",
        "Skills de un proyecto activas en todos",
        Estado::Aviso,
        format!(
            "Hay enlaces a skills de proyectos en {1}: {0}. Claude Code las ofrece en todos los demás. Las pusiste tú o las dejó una versión anterior de Engram. Si no las quieres en todas partes, borra esos enlaces: cada skill sigue en su proyecto",
            enlaces.join(", "),
            hogar.join(".claude").join("skills").display()
        ),
        None,
    );
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::instalador::enlace::crear_enlace_de_carpeta;
    use std::path::Path;

    fn enlazar(base: &Path, nombre: &str, destino: &Path) {
        std::fs::create_dir_all(destino).unwrap();
        std::fs::write(destino.join("SKILL.md"), "# x\n").unwrap();
        let carpeta = base.join("home").join(".claude").join("skills");
        std::fs::create_dir_all(&carpeta).unwrap();
        crear_enlace_de_carpeta(
            &destino.to_string_lossy(),
            &carpeta.join(nombre).to_string_lossy(),
        )
        .unwrap();
    }

    fn linea(base: &Path) -> Option<(Estado, String)> {
        let mut informe = Informe::default();
        skills_enlazadas(&Mundo::de_prueba(base), &mut informe);
        informe.comprobaciones.pop().map(|c| (c.estado, c.detalle))
    }

    /// Sale el enlace a la skill de un proyecto, con su nombre y su carpeta; no salen el de una
    /// carpeta suelta del usuario, el de un clon de Engram ni una skill que no es un enlace. Y nada
    /// se borra.
    #[test]
    fn solo_se_ensenan_los_enlaces_a_skills_de_proyectos() {
        let base = std::env::temp_dir().join(format!("engram-salud-sk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let globales = base.join("home").join(".claude").join("skills");
        std::fs::create_dir_all(globales.join("real")).unwrap();
        enlazar(&base, "suelta", &base.join("mis-skills").join("suelta"));
        let clon = base.join("clon");
        enlazar(
            &base,
            "SLE-minar",
            &clon.join(".claude").join("skills").join("SLE-minar"),
        );
        std::fs::write(clon.join("package.json"), r#"{"name":"sugo-labs-engram"}"#).unwrap();
        assert_eq!(linea(&base), None);

        let proyecto = base.join("proyecto");
        enlazar(
            &base,
            "antigua",
            &proyecto.join(".claude").join("skills").join("antigua"),
        );
        let (estado, detalle) = linea(&base).unwrap();
        assert_eq!(estado, Estado::Aviso);
        assert!(
            detalle.contains("«antigua»") && detalle.contains(&*proyecto.to_string_lossy()),
            "{detalle}"
        );
        assert!(
            !detalle.contains("suelta") && !detalle.contains("SLE-minar"),
            "{detalle}"
        );
        assert!(std::fs::symlink_metadata(globales.join("antigua")).is_ok());
        let _ = std::fs::remove_dir_all(&base);
    }
}
