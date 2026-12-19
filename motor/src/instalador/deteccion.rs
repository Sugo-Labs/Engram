//! Detección del cliente y de las herramientas instaladas (porte de `bin/detect-ide.js`).
//!
//! DOS preguntas distintas que no deben confundirse nunca más (incidente de 4.14.x):
//! - «¿en qué cliente corre este proceso?» ([`detectar`]): señales del ENTORNO y del directorio de
//!   trabajo. Decide la estrategia (PUSH/PULL) y la plantilla del `CLAUDE.md`.
//! - «¿qué clientes están INSTALADOS en la máquina?» ([`claude_code_instalado`],
//!   [`antigravity_instalado`]): señales de DISCO. Decide dónde cablear, aunque el instalador se
//!   ejecute desde una terminal normal.
//!
//! Reglas que NO deben cambiar, cada una con su incidente: una CREDENCIAL (`GEMINI_API_KEY`) no es
//! un IDE (el demonio carga el `.env` con esa clave y etiquetaba a todos los runners como
//! «antigravity»), y la carpeta `.claude/` tampoco es señal de Antigravity (la crea el propio
//! instalador).
//!
//! Puerta pública: [`Cliente`], [`Deteccion`], [`detectar`], [`claude_code_instalado`],
//! [`antigravity_instalado`].

use super::editores::carpetas_de_extensiones;
use super::entorno::{variable_verdadera, Entorno};
use crate::compat_js::{a_minusculas, nombres_de_carpeta};
use std::path::Path;

/// Cliente detectado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cliente {
    /// Claude Code.
    ClaudeCode,
    /// Agent hooks de VS Code (vista previa).
    VsCode,
    /// Cursor 1.7 o posterior.
    Cursor,
    /// Antigravity.
    Antigravity,
    /// Ollama sin interfaz.
    Ollama,
    /// Ninguna señal.
    Desconocido,
}

impl Cliente {
    /// Nombre tal cual lo imprime el instalador de Node (`detected`).
    pub fn nombre(self) -> &'static str {
        match self {
            Cliente::ClaudeCode => "Claude Code",
            Cliente::VsCode => "VS Code (Agent hooks)",
            Cliente::Cursor => "Cursor 1.7+",
            Cliente::Antigravity => "Antigravity",
            Cliente::Ollama => "Ollama (headless)",
            Cliente::Desconocido => "Headless / Unknown",
        }
    }
}

/// Resultado de [`detectar`]: el cliente y las capacidades que el instalador consulta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Deteccion {
    /// Cliente detectado.
    pub cliente: Cliente,
    /// Confianza (0 a 100).
    pub confianza: u8,
    /// ¿El cliente admite inyección automática de contexto (PUSH)?
    pub puede_empujar: bool,
    /// ¿Admite que el agente consulte la memoria a mano (PULL)?
    pub puede_tirar: bool,
    /// ¿Lee el cliente el `AGENTS.md` del workspace? Solo se afirma para clientes que este
    /// detector reconoce y que lo leen de forma nativa; el resto es opt-in del instalador.
    pub lee_agents_md: bool,
    /// Señales de disco de Antigravity (independientes del cliente en ejecución).
    pub antigravity_instalado: bool,
    /// ¿El cliente admite hooks?
    pub tiene_hooks: bool,
    /// ¿El cliente admite inyección de contexto?
    pub tiene_inyeccion: bool,
    /// Variables de entorno que justificaron la detección (clave, valor mostrado).
    pub variables: Vec<(&'static str, String)>,
    /// Ficheros de configuración hallados (nombre, marca).
    pub ficheros: Vec<(&'static str, &'static str)>,
    /// Recomendaciones, la del cliente primero y la de la estrategia al final.
    pub recomendaciones: Vec<&'static str>,
}

impl Deteccion {
    /// Estrategia recomendada: `PUSH (automático)`, `PULL (manual)` o `NONE (fallback)`.
    pub fn estrategia(&self) -> &'static str {
        if self.puede_empujar {
            "PUSH (automático)"
        } else if self.puede_tirar {
            "PULL (manual)"
        } else {
            "NONE (fallback)"
        }
    }
}

/// ¿Hay herramientas de Claude Code instaladas? Señal de DISCO: existe `~/.claude`.
///
/// Causa raíz de que sea distinta de [`detectar`]: el instalador gateaba el cableado por el
/// cliente DETECTADO, así que ejecutado desde una terminal normal («Headless / Unknown») omitía
/// los hooks aunque Claude Code estuviera instalado y los hooks nuevos de una versión no llegaban
/// al `settings.json`.
pub fn claude_code_instalado(entorno: &Entorno) -> bool {
    Path::new(&entorno.unir(&[&entorno.home, ".claude"])).exists()
}

/// ¿Hay herramientas de Antigravity instaladas? Señales de DISCO: su configuración, su CLI `agy`
/// o la extensión de VS Code que empaqueta el mismo backend.
pub fn antigravity_instalado(entorno: &Entorno) -> bool {
    if Path::new(&entorno.unir(&[&entorno.home, ".gemini", "config"])).exists() {
        return true;
    }
    let hay = |dir: String, casa: &dyn Fn(&str) -> bool| {
        nombres_de_carpeta(Path::new(&dir)).is_ok_and(|ns| ns.iter().any(|n| casa(n)))
    };
    // `^agy(\.|$)` sin distinguir mayúsculas.
    let es_agy = |n: &str| {
        let m = a_minusculas(n);
        m == "agy" || m.starts_with("agy.")
    };
    if hay(entorno.unir(&[&entorno.home, ".gemini", "bin"]), &es_agy) {
        return true;
    }
    // Las extensiones de TODOS los editores de la familia (lista en `editores`), no solo VS Code.
    carpetas_de_extensiones(&entorno.home).iter().any(|dir| {
        hay(dir.to_string_lossy().into_owned(), &|n| {
            a_minusculas(n).starts_with("google.google-antigravity-")
        })
    })
}

/// ¿Corre ESTE proceso dentro de Antigravity? Solo cuentan las variables `ANTIGRAVITY_*` que
/// emite el propio host al lanzarlo.
fn dentro_de_antigravity(entorno: &Entorno) -> bool {
    entorno
        .variables
        .keys()
        .any(|k| k.starts_with("ANTIGRAVITY_"))
}

/// Detecta el cliente actual, en cascada (gana la primera señal que se cumple).
pub fn detectar(entorno: &Entorno) -> Deteccion {
    // Las señales por directorio se buscan en el directorio de ORIGEN, no en el de escritura: en
    // la primera instalación el relevo corre con `cwd` en la carpeta de datos, donde nunca hay
    // `.vscode` ni `.cursor`, y el cliente del usuario caía a «desconocido».
    let existe_en_cwd = |partes: &[&str]| {
        let mut todas = vec![entorno.cwd_origen.as_str()];
        todas.extend_from_slice(partes);
        Path::new(&entorno.unir(&todas)).exists()
    };
    // Claude Code no expone su API key al lanzar `node` desde su terminal, pero sí CLAUDECODE y
    // CLAUDE_CODE_ENTRYPOINT: mirar solo la clave hacía que el instalador cayera en la rama PULL
    // y no cablease los hooks.
    let claude = [
        "CLAUDE_CODE_API_KEY",
        "CLAUDECODE",
        "CLAUDE_CODE_ENTRYPOINT",
    ]
    .iter()
    .any(|v| variable_verdadera(entorno, v));
    let valor = |v: &str| entorno.variable(v).unwrap_or_default().to_owned();
    // Tabla de la cascada: cliente, confianza, hooks, inyección, PUSH, PULL, lee AGENTS.md.
    let (cliente, confianza, hooks, inyeccion, empujar, tirar, agents) = if claude {
        (Cliente::ClaudeCode, 95, true, true, true, false, false)
    } else if existe_en_cwd(&[".vscode", "hooks.json"]) {
        (Cliente::VsCode, 90, true, true, true, false, true)
    } else if variable_verdadera(entorno, "CURSOR_SESSION_ID") || existe_en_cwd(&[".cursor"]) {
        (Cliente::Cursor, 85, true, false, false, true, true)
    } else if dentro_de_antigravity(entorno) {
        (Cliente::Antigravity, 90, true, true, true, true, false)
    } else if variable_verdadera(entorno, "OLLAMA_HOST") {
        (Cliente::Ollama, 60, false, false, false, true, false)
    } else {
        (Cliente::Desconocido, 40, false, false, false, true, false)
    };
    let mut variables = Vec::new();
    let mut ficheros = Vec::new();
    let mut recomendaciones = Vec::new();
    match cliente {
        Cliente::ClaudeCode => variables.push((
            "CLAUDE_CODE",
            if variable_verdadera(entorno, "CLAUDECODE") {
                "CLAUDECODE=1".to_owned()
            } else if variable_verdadera(entorno, "CLAUDE_CODE_ENTRYPOINT") {
                format!("ENTRYPOINT={}", valor("CLAUDE_CODE_ENTRYPOINT"))
            } else {
                "API_KEY".to_owned()
            },
        )),
        Cliente::VsCode => ficheros.push(("hooks.json", "✓")),
        Cliente::Cursor => {
            variables.push((
                "CURSOR_SESSION_ID",
                if variable_verdadera(entorno, "CURSOR_SESSION_ID") {
                    "✓"
                } else {
                    "✗"
                }
                .to_owned(),
            ));
            recomendaciones.push("Usar PULL + behavioral hooks en CLAUDE.md");
        }
        Cliente::Antigravity => {
            variables.push(("ANTIGRAVITY", "✓".to_owned()));
            recomendaciones.push("PUSH por hooks.json (arranque persistente + bloque de turno + toques tras una tool + cierre) con PULL de respaldo");
        }
        Cliente::Ollama => {
            variables.push(("OLLAMA_HOST", valor("OLLAMA_HOST")));
            recomendaciones.push("MCP de línea de comando; PULL strategy recomendada");
        }
        Cliente::Desconocido => {
            recomendaciones.push("Asumir PULL strategy; configure env vars si es necesario");
        }
    }
    let mut d = Deteccion {
        cliente,
        confianza,
        puede_empujar: empujar,
        puede_tirar: tirar,
        lee_agents_md: agents,
        antigravity_instalado: antigravity_instalado(entorno),
        tiene_hooks: hooks,
        tiene_inyeccion: inyeccion,
        variables,
        ficheros,
        recomendaciones,
    };
    d.recomendaciones.push(if empujar {
        "Memoria se inyecta automáticamente en contexto."
    } else if tirar {
        "Usar behavioral hooks en CLAUDE.md para invocar recall()."
    } else {
        "Considere usar un IDE con soporte de hooks."
    });
    d
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::instalador::entorno::Reloj;
    use crate::tuberia::Plataforma;

    fn entorno(vars: &[(&str, &str)]) -> Entorno {
        let base = std::env::temp_dir().join(format!("engram-det-{}", std::process::id()));
        let b = base.to_string_lossy().into_owned();
        Entorno {
            plataforma: Plataforma::actual(),
            home: format!("{b}-home-inexistente"),
            cwd: format!("{b}-cwd-inexistente"),
            cwd_origen: format!("{b}-cwd-inexistente"),
            raiz: b,
            variables: vars
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            reloj: Reloj::Sistema,
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "0".into(),
        }
    }

    #[test]
    fn las_senales_de_directorio_se_buscan_en_el_origen_no_en_el_de_escritura() {
        // Causa: el relevo de la primera instalación corre con `cwd` en la carpeta de datos; el
        // `.vscode/hooks.json` está en el proyecto del usuario (el origen).
        let base = std::env::temp_dir().join(format!("engram-det-origen-{}", std::process::id()));
        let proyecto = base.join("proyecto");
        let datos = base.join("datos");
        std::fs::create_dir_all(proyecto.join(".vscode")).unwrap();
        std::fs::create_dir_all(&datos).unwrap();
        std::fs::write(proyecto.join(".vscode").join("hooks.json"), "{}").unwrap();
        let mut e = entorno(&[]);
        e.cwd = datos.to_string_lossy().into_owned();
        e.cwd_origen = proyecto.to_string_lossy().into_owned();
        let d = detectar(&e);
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(d.cliente, Cliente::VsCode);
    }

    #[test]
    fn cascada_de_senales() {
        // Vector 23 de la especificación y la prioridad entre señales.
        let d = detectar(&entorno(&[("CLAUDECODE", "1")]));
        assert_eq!(d.cliente, Cliente::ClaudeCode);
        assert!(d.puede_empujar && !d.lee_agents_md);
        assert_eq!(d.estrategia(), "PUSH (automático)");
        let d = detectar(&entorno(&[("CURSOR_SESSION_ID", "x")]));
        assert_eq!(d.cliente, Cliente::Cursor);
        assert!(d.lee_agents_md && d.estrategia() == "PULL (manual)");
        assert_eq!(
            detectar(&entorno(&[("ANTIGRAVITY_X", "1")])).cliente,
            Cliente::Antigravity
        );
        assert_eq!(
            detectar(&entorno(&[("OLLAMA_HOST", "h")])).cliente,
            Cliente::Ollama
        );
        let d = detectar(&entorno(&[]));
        assert_eq!((d.cliente, d.confianza), (Cliente::Desconocido, 40));
        assert!(!d.lee_agents_md);
        // Una credencial no es un IDE.
        assert_eq!(
            detectar(&entorno(&[("GEMINI_API_KEY", "k")])).cliente,
            Cliente::Desconocido
        );
        // Claude Code gana a Cursor.
        assert_eq!(
            detectar(&entorno(&[("CLAUDECODE", "1"), ("CURSOR_SESSION_ID", "x")])).cliente,
            Cliente::ClaudeCode
        );
        // Variable vacía = no definida.
        assert_eq!(
            detectar(&entorno(&[("CLAUDECODE", "")])).cliente,
            Cliente::Desconocido
        );
    }
}
