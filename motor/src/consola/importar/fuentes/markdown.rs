//! Memorias en markdown con frontmatter (`parseMdFile`, `inferTopicFromName` y los colectores de
//! carpeta de `bin/import.js`): el formato de la auto-memoria de Claude Code.
//!
//! ```text
//! ---
//! name: <texto>
//! description: <texto>          # preferido para el trigger
//! ---
//! <cuerpo de al menos 10 caracteres>   # pasa a ser la lesson
//! ```
//!
//! Un fichero sin frontmatter, sin trigger o con cuerpo corto se DESCARTA en silencio (no cuenta
//! ni como inválida): así lo hace Node y la paridad se mide contra él.

use std::path::Path;

use super::yaml::{self, ValorYaml};
use super::ErrorFuente;
use crate::compat_js::{longitud_utf16, nombres_de_carpeta, recortar_js};
use crate::json::{Objeto, Valor};

/// Familias de topic conocidas, en el orden en que se prueban (`KNOWN_FAMILIES`).
const FAMILIAS: [&str; 9] = [
    "miura-recall",
    "sugo-cache",
    "sugo-ia",
    "sugo-fw",
    "sugo-erp",
    "mcp",
    "wp",
    "nginx",
    "node",
];

/// Cuerpo mínimo, en unidades UTF-16 como `body.length`.
const CUERPO_MINIMO: usize = 10;

/// Lo extraído de un fichero válido.
struct Parseada {
    trigger: String,
    lesson: String,
    topic: Option<String>,
}

/// `path.basename(ruta, '.md')`.
fn nombre_sin_extension(ruta: &Path) -> String {
    let base = ruta
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    match base.strip_suffix(".md") {
        Some(sin) if !sin.is_empty() => sin.to_owned(),
        _ => base,
    }
}

/// Infiere el topic del nombre del fichero: `project-miura-recall-foo` da `miura-recall`; sin
/// familia conocida, los dos primeros segmentos tras el prefijo; con uno solo, ese; sin prefijo,
/// nada.
pub(super) fn inferir_topic(nombre: &str) -> Option<String> {
    let partes: Vec<&str> = nombre.split('-').collect();
    if partes.len() < 2 {
        return None;
    }
    let resto = &partes[1..];
    if resto.len() >= 2 {
        if let Some(f) = FAMILIAS.iter().find(|f| nombre.contains(**f)) {
            return Some((*f).to_owned());
        }
        return Some(resto[..2].join("-"));
    }
    Some(resto[0].to_owned())
}

/// `^---\r?\n([\s\S]*?)\r?\n---\r?\n([\s\S]*)$`: devuelve el frontmatter y el cuerpo. El
/// frontmatter acaba en la PRIMERA línea que sea solo `---`.
fn partir_frontmatter(contenido: &str) -> Option<(&str, &str)> {
    let resto = contenido.strip_prefix("---")?;
    let inicio = resto
        .strip_prefix("\r\n")
        .or_else(|| resto.strip_prefix('\n'))?;
    let mut desde = 0;
    while let Some(p) = inicio[desde..].find("\n---") {
        let cierre = desde + p;
        let tras = &inicio[cierre + 4..];
        let cuerpo = tras
            .strip_prefix("\r\n")
            .or_else(|| tras.strip_prefix('\n'));
        if let Some(cuerpo) = cuerpo {
            let fm = &inicio[..cierre];
            return Some((fm.strip_suffix('\r').unwrap_or(fm), cuerpo));
        }
        desde = cierre + 1;
    }
    None
}

/// Lee un `.md`. `Ok(None)` es un fichero descartado.
fn parsear(ruta: &Path) -> Result<Option<Parseada>, ErrorFuente> {
    let bytes = super::leer_fuente(ruta, ErrorFuente::ejecucion, "")?;
    let contenido = String::from_utf8_lossy(&bytes);
    let Some((crudo, cuerpo)) = partir_frontmatter(&contenido) else {
        return Ok(None);
    };
    let cuerpo = recortar_js(cuerpo);
    let fm = yaml::leer(crudo);
    let elegido = [fm.obtener("description"), fm.obtener("name")]
        .into_iter()
        .flatten()
        .find(|v| v.es_verdadero());
    let trigger = match elegido {
        None => return Ok(None),
        Some(ValorYaml::Texto(t)) => recortar_js(t).to_owned(),
        // `description:` sin valor abre un mapa, que es verdadero: en Node `trigger.trim()` revienta.
        Some(ValorYaml::Mapa(_)) => {
            return Err(ErrorFuente::ejecucion(
                "trigger.trim is not a function".to_owned(),
            ))
        }
    };
    if cuerpo.is_empty() || longitud_utf16(cuerpo) < CUERPO_MINIMO {
        return Ok(None);
    }
    Ok(Some(Parseada {
        trigger,
        lesson: cuerpo.to_owned(),
        topic: inferir_topic(&nombre_sin_extension(ruta)),
    }))
}

/// El objeto candidato de un fichero válido, con las claves en el orden de Node (`trigger`,
/// `lesson`, `topic`, `sector`, y luego las de origen).
fn a_candidata(p: Parseada, origen: Vec<(&str, String)>) -> Objeto {
    let mut c = Objeto::new();
    c.insertar("trigger", Valor::Texto(p.trigger));
    c.insertar("lesson", Valor::Texto(p.lesson));
    c.insertar("topic", p.topic.map_or(Valor::Nulo, Valor::Texto));
    c.insertar("sector", Valor::Texto("agnóstico".to_owned()));
    for (k, v) in origen {
        c.insertar(k, Valor::Texto(v));
    }
    c
}

/// Los `.md` de una carpeta (no recursivo, sin `MEMORY.md`) como candidatas. `proyecto` marca de
/// qué proyecto de Claude vienen (`_source_project`).
pub(super) fn de_carpeta(dir: &Path, proyecto: Option<&str>) -> Result<Vec<Objeto>, ErrorFuente> {
    let mut candidatas = Vec::new();
    let nombres = nombres_de_carpeta(dir).map_err(|e| ErrorFuente::ejecucion(e.to_string()))?;
    for nombre in nombres
        .into_iter()
        .filter(|f| f.ends_with(".md") && f != "MEMORY.md")
    {
        if let Some(p) = parsear(&dir.join(&nombre))? {
            let mut origen = Vec::new();
            if let Some(proy) = proyecto {
                origen.push(("_source_project", proy.to_owned()));
            }
            origen.push(("_source_name", nombre));
            candidatas.push(a_candidata(p, origen));
            super::comprobar_cantidad(candidatas.len())?;
        }
    }
    Ok(candidatas)
}

/// Un `.md` suelto como candidata (o ninguna si se descarta).
pub(super) fn de_fichero(ruta: &Path) -> Result<Vec<Objeto>, ErrorFuente> {
    Ok(parsear(ruta)?
        .map(|p| {
            let nombre = ruta
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            vec![a_candidata(p, vec![("_source_name", nombre)])]
        })
        .unwrap_or_default())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn topic_por_familia_o_por_segmentos() {
        assert_eq!(
            inferir_topic("project-miura-recall-foo").as_deref(),
            Some("miura-recall")
        );
        assert_eq!(
            inferir_topic("feedback-sugo-cache-bar").as_deref(),
            Some("sugo-cache")
        );
        assert_eq!(
            inferir_topic("reference-mcp-antigravity-config").as_deref(),
            Some("mcp")
        );
        assert_eq!(
            inferir_topic("reference-foo-bar-baz").as_deref(),
            Some("foo-bar")
        );
        assert_eq!(inferir_topic("user-baz").as_deref(), Some("baz"));
        assert_eq!(inferir_topic("solo"), None);
        // Con un solo segmento tras el prefijo no se prueban las familias (como Node).
        assert_eq!(inferir_topic("x-node").as_deref(), Some("node"));
        assert_eq!(inferir_topic("x-").as_deref(), Some(""));
    }

    #[test]
    fn frontmatter_hasta_la_primera_linea_de_tres_guiones() {
        let (fm, cuerpo) = partir_frontmatter("---\nname: a\n---\ncuerpo\n---\nmás").unwrap();
        assert_eq!((fm, cuerpo), ("name: a", "cuerpo\n---\nmás"));
        let (fm, cuerpo) = partir_frontmatter("---\r\nname: a\r\n---\r\ncuerpo").unwrap();
        assert_eq!((fm, cuerpo), ("name: a", "cuerpo"));
        // `----` no cierra; sin cierre no hay frontmatter; con BOM tampoco.
        assert!(partir_frontmatter("---\nname: a\n----\nx").is_none());
        assert!(partir_frontmatter("---\nname: a\n").is_none());
        assert!(partir_frontmatter("\u{FEFF}---\nname: a\n---\nx").is_none());
        // Frontmatter vacío: hace falta una línea en blanco antes del cierre.
        assert_eq!(partir_frontmatter("---\n\n---\nc").unwrap(), ("", "c"));
        assert!(partir_frontmatter("---\n---\nc").is_none());
    }
}
