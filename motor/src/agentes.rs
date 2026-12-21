//! ¿Este subagente arrancará CON o SIN el `CLAUDE.md` del usuario? (porte de
//! `src/agent-definitions.js`).
//!
//! Causa raíz: en Claude Code las preferencias del usuario entran por la vía NATIVA del cliente
//! (el `CLAUDE.md` global importa el espejo de preferencias), pero esa vía NO llega a todos los
//! subagentes: los integrados `Explore` y `Plan` la omiten y una definición con `omitClaudeMd`
//! también. Hay subagentes que trabajan sin las preferencias del usuario y nadie se entera;
//! este módulo responde a la pregunta para que el hook de arranque de subagente decida si tiene
//! que suplir esa vía.
//!
//! INVARIANTE CONSERVADOR: ante la duda se responde «SÍ carga» (el comportamiento por defecto
//! del cliente). Equivocarse hacia «no carga» inyectaría a un agente que YA tiene las
//! preferencias un aviso diciéndole que no las tiene, y de ahí una llamada redundante.
//!
//! La lista de integrados vive en `recursos/agentes.json` (común a Node y Rust, incrustada: ver
//! [`crate::recursos`]). El frontmatter de un agente es `clave: valor` plano; no se trae un
//! analizador de YAML para leer un booleano.
//!
//! El barrido de una carpeta sigue el orden de `readdirSync` ([`crate::compat_js::nombres_de_carpeta`]),
//! que solo importa si dos definiciones declaran el mismo `name`. Divergencia aceptada: una
//! clave de frontmatter `__proto__` no se descarta como haría la asignación de JavaScript, pero
//! ninguna consulta la lee.
//!
//! Puerta pública: [`integrados_sin_claude_md`], [`parsear_frontmatter`],
//! [`buscar_definicion`], [`Definicion`], [`carga_claude_md`], [`Carga`].

use crate::compat_js::{a_minusculas, nombres_de_carpeta, recortar_js};
use crate::error::ErrorRecursos;
use crate::json::Valor;
use crate::lectura_acotada::{leer_texto_laxo, TOPE_FICHERO_DE_USUARIO};
use crate::recursos::{datos, forma, Fichero};
use crate::regex::Regex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Agentes INTEGRADOS del cliente que, por diseño, no cargan ningún `CLAUDE.md`. No tienen
/// fichero de definición en disco, así que la única forma de saberlo es esta lista.
///
/// # Errors
///
/// [`ErrorRecursos`] si el fichero de datos incrustado no tiene la forma esperada.
pub fn integrados_sin_claude_md() -> Result<&'static [String], ErrorRecursos> {
    static L: OnceLock<Result<Vec<String>, ErrorRecursos>> = OnceLock::new();
    L.get_or_init(|| {
        let lista = datos(Fichero::Agentes)?
            .campo("integrados_sin_claude_md")
            .and_then(Valor::como_lista)
            .ok_or_else(|| {
                forma(
                    Fichero::Agentes,
                    "falta la lista `integrados_sin_claude_md`",
                )
            })?;
        lista
            .iter()
            .map(|v| {
                v.como_texto()
                    .map(str::to_string)
                    .ok_or_else(|| forma(Fichero::Agentes, "la lista solo admite textos"))
            })
            .collect()
    })
    .as_ref()
    .map(Vec::as_slice)
    .map_err(Clone::clone)
}

/// Definición de agente localizada en disco.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definicion {
    /// Ruta del fichero `.md`.
    pub ruta: PathBuf,
    /// Pares `clave: valor` del frontmatter, en crudo (sin comillas envolventes).
    pub frontmatter: HashMap<String, String>,
}

/// Veredicto de [`carga_claude_md`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Carga {
    /// ¿Cargará el `CLAUDE.md` del usuario (y con él el espejo de preferencias)?
    pub carga: bool,
    /// Texto de diagnóstico para telemetría y depurado; no se le enseña al agente.
    pub motivo: String,
}

/// Cabecera `---` ... `---` de un fichero de agente.
fn cabecera() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, "^\u{feff}?---\\r?\\n([\\s\\S]*?)\\r?\\n---", "")
}

/// Una línea `clave: valor` del frontmatter.
fn par() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, "^([A-Za-z_][\\w-]*)\\s*:\\s*(.*)$", "")
}

/// Extrae el frontmatter YAML-plano de un fichero de definición de agente.
///
/// Deliberadamente mínimo: pares `clave: valor` entre los dos `---`, sin anidar ni listas. Es
/// TODO lo que se necesita (`name`, `omitClaudeMd`) y evita una dependencia de YAML en un módulo
/// que corre en el arranque de cada subagente. Sin frontmatter, vacío.
pub fn parsear_frontmatter(texto: &str) -> HashMap<String, String> {
    let mut salida = HashMap::new();
    let (Some(cab), Some(linea)) = (cabecera(), par()) else {
        return salida;
    };
    let Ok(Some(m)) = cab.buscar(texto) else {
        return salida;
    };
    let Some(cuerpo) = m.grupo(1) else {
        return salida;
    };
    // `split(/\r?\n/)`: el `\r` solo se retira si va seguido de salto de línea.
    let trozos: Vec<&str> = cuerpo.split('\n').collect();
    for (i, trozo) in trozos.iter().enumerate() {
        let linea_limpia = if i + 1 < trozos.len() {
            trozo.strip_suffix('\r').unwrap_or(trozo)
        } else {
            trozo
        };
        let Ok(Some(kv)) = linea.buscar(linea_limpia) else {
            continue;
        };
        let (Some(clave), Some(valor)) = (kv.grupo(1), kv.grupo(2)) else {
            continue;
        };
        // Se retiran comillas envolventes (`omitClaudeMd: "true"` y `: true` son el mismo valor
        // para quien escribe el fichero): `.replace(/^["']|["']$/g, '')` quita una comilla al
        // principio y una al final, cada una por separado.
        let v = recortar_js(valor);
        let v = v.strip_prefix(['"', '\'']).unwrap_or(v);
        let v = v.strip_suffix(['"', '\'']).unwrap_or(v);
        salida.insert(clave.to_string(), v.to_string());
    }
    salida
}

/// ¿Es `nombre` un único componente de ruta normal (sin separadores, `..` ni letra de unidad)?
fn es_nombre_simple(nombre: &str) -> bool {
    // La barra invertida se rechaza también en Unix, donde `Path` la tomaría por un carácter más.
    if nombre.contains('\\') {
        return false;
    }
    let mut componentes = Path::new(nombre).components();
    matches!(
        (componentes.next(), componentes.next()),
        (Some(std::path::Component::Normal(_)), None)
    )
}

/// Frontmatter de un fichero, o `None` si no se pudo leer.
fn leer_frontmatter(ruta: &Path) -> Option<HashMap<String, String>> {
    // Con tope: se barre cada `.md` de la carpeta de agentes en cada arranque de subagente y un
    // fichero ajeno enorme no debe cargarse entero.
    let texto = leer_texto_laxo(ruta, TOPE_FICHERO_DE_USUARIO).ok()?;
    Some(parsear_frontmatter(&texto))
}

/// Localiza el fichero de definición de un agente por su nombre.
///
/// Orden = el de la doc del cliente: primero el ámbito de PROYECTO (`<cwd>/.claude/agents/`),
/// luego el de USUARIO (`<home>/.claude/agents/`); el de proyecto gana. Dentro de cada carpeta
/// se prueba `<nombre>.md` y, si no está, se BARRE buscando el fichero cuyo frontmatter declare
/// ese `name`: el nombre del agente lo fija el campo `name`, no el del fichero, y confiar solo
/// en el del fichero fallaría en toda definición renombrada.
///
/// `cwd` es la raíz del workspace del PAYLOAD del hook, no la del proceso (el hook puede correr
/// dentro del demonio, cuyo cwd es la instalación); `home` lo pone quien llama (los tests lo
/// inyectan). Vacíos o ausentes no se miran.
pub fn buscar_definicion(
    tipo_agente: &str,
    cwd: Option<&Path>,
    home: Option<&Path>,
) -> Option<Definicion> {
    if tipo_agente.is_empty() {
        return None;
    }
    let carpetas: Vec<PathBuf> = [cwd, home]
        .into_iter()
        .flatten()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join(".claude").join("agents"))
        .collect();

    for dir in carpetas {
        if !dir.exists() {
            continue;
        }
        // (1) Convención habitual: el fichero se llama como el agente. Si no se puede leer
        // (carpeta con ese nombre, permisos) se sigue barriendo: no se rinde por un fichero roto.
        // `tipo_agente` viene del payload del hook: con separadores o `..` el `join` saldría de
        // `.claude/agents` y leería el frontmatter de cualquier `.md`. Solo un nombre simple.
        let directo = dir.join(format!("{tipo_agente}.md"));
        if es_nombre_simple(tipo_agente) && directo.exists() {
            if let Some(frontmatter) = leer_frontmatter(&directo) {
                return Some(Definicion {
                    ruta: directo,
                    frontmatter,
                });
            }
        }
        // (2) Barrido por el campo `name` (definición renombrada). Carpeta ilegible: se prueba
        // el siguiente ámbito.
        let Ok(nombres) = nombres_de_carpeta(&dir) else {
            continue;
        };
        let nombres = nombres.into_iter().filter(|n| n.ends_with(".md"));
        for nombre in nombres {
            let ruta = dir.join(&nombre);
            let Some(frontmatter) = leer_frontmatter(&ruta) else {
                continue;
            };
            if frontmatter.get("name").map(String::as_str) == Some(tipo_agente) {
                return Some(Definicion { ruta, frontmatter });
            }
        }
    }
    None
}

/// ¿El subagente de este tipo cargará el `CLAUDE.md` del usuario?
///
/// Orden de decisión: sin tipo, carga; una definición de usuario o de proyecto manda
/// (`omitClaudeMd: true` en el frontmatter, cliente 2.1.271 o posterior, arranca sin el
/// `CLAUDE.md` y por tanto sin el espejo de preferencias); solo sin definición se mira la lista de
/// integrados (que no cargan) y, si el tipo tampoco está en ella (integrados con `CLAUDE.md` y
/// agentes de plugin, cuya definición no es legible desde aquí), se asume el comportamiento por
/// defecto del cliente: carga. La definición va antes que la lista porque el usuario puede
/// redefinir un integrado (`~/.claude/agents/Explore.md`) y entonces vale lo que él declara.
///
/// # Errors
///
/// [`ErrorRecursos`] si el fichero de datos incrustado no tiene la forma esperada.
pub fn carga_claude_md(
    tipo_agente: &str,
    cwd: Option<&Path>,
    home: Option<&Path>,
) -> Result<Carga, ErrorRecursos> {
    let veredicto = |carga: bool, motivo: String| Carga { carga, motivo };
    if tipo_agente.is_empty() {
        return Ok(veredicto(
            true,
            "sin agent_type: se asume el comportamiento por defecto".to_string(),
        ));
    }
    let Some(def) = buscar_definicion(tipo_agente, cwd, home) else {
        if integrados_sin_claude_md()?.iter().any(|a| a == tipo_agente) {
            return Ok(veredicto(
                false,
                format!("agente integrado «{tipo_agente}»: omite CLAUDE.md por diseño"),
            ));
        }
        return Ok(veredicto(
            true,
            "definición no encontrada: se asume el comportamiento por defecto".to_string(),
        ));
    };
    let omite = def
        .frontmatter
        .get("omitClaudeMd")
        .is_some_and(|v| a_minusculas(v) == "true");
    Ok(if omite {
        veredicto(
            false,
            format!("omitClaudeMd en la definición de «{tipo_agente}»"),
        )
    } else {
        veredicto(
            true,
            format!("definición de «{tipo_agente}» sin omitClaudeMd"),
        )
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn integrados_reales() {
        let l = integrados_sin_claude_md().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(l, ["Explore", "Plan"]);
    }

    #[test]
    fn frontmatter_basico() {
        let fm = parsear_frontmatter("---\nname: x\nomitClaudeMd: \"true\"\n---\ncuerpo");
        assert_eq!(fm.get("name").map(String::as_str), Some("x"));
        assert_eq!(fm.get("omitClaudeMd").map(String::as_str), Some("true"));
        assert!(parsear_frontmatter("sin cabecera").is_empty());
        assert!(parsear_frontmatter("---\n---\nx").is_empty());
    }

    #[test]
    fn sin_tipo_se_asume_que_carga() {
        let v = carga_claude_md("", None, None).unwrap_or_else(|e| panic!("{e}"));
        assert!(v.carga);
    }

    /// Carpeta personal temporal con `agents/<nombre>.md` de contenido dado.
    fn home_con_agente(etiqueta: &str, nombre: &str, contenido: &str) -> std::path::PathBuf {
        let home =
            std::env::temp_dir().join(format!("engram-agentes-{etiqueta}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let dir = home.join(".claude").join("agents");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{nombre}.md")), contenido).unwrap();
        home
    }

    #[test]
    fn la_definicion_de_usuario_manda_sobre_la_lista_de_integrados() {
        let carga = |home: &Path| {
            carga_claude_md("Explore", None, Some(home))
                .unwrap_or_else(|e| panic!("{e}"))
                .carga
        };
        let sin_omitir = home_con_agente("sin", "Explore", "---\nname: Explore\n---\ncuerpo");
        assert!(carga(&sin_omitir));
        let omitiendo = home_con_agente(
            "omite",
            "Explore",
            "---\nname: Explore\nomitClaudeMd: true\n---\ncuerpo",
        );
        assert!(!carga(&omitiendo));
        let _ = std::fs::remove_dir_all(&sin_omitir);
        let _ = std::fs::remove_dir_all(&omitiendo);
    }

    #[test]
    fn sin_definicion_manda_la_lista_de_integrados_y_si_no_carga() {
        let vacia =
            std::env::temp_dir().join(format!("engram-agentes-vacia-{}", std::process::id()));
        std::fs::create_dir_all(&vacia).unwrap();
        let carga = |tipo: &str| {
            carga_claude_md(tipo, None, Some(&vacia))
                .unwrap_or_else(|e| panic!("{e}"))
                .carga
        };
        assert!(!carga("Explore"));
        assert!(!carga("Plan"));
        assert!(carga("tipo-desconocido"));
        let _ = std::fs::remove_dir_all(&vacia);
    }
}

#[cfg(test)]
mod pruebas_nombre_simple {
    use super::es_nombre_simple;

    #[test]
    fn solo_un_componente_normal_es_nombre_simple() {
        assert!(es_nombre_simple("revisor"));
        assert!(es_nombre_simple("mi-agente.v2"));
        for malo in ["../x", "a/b", "a\\b", "..", "/abs", ""] {
            assert!(!es_nombre_simple(malo), "{malo}");
        }
    }
}
