//! Ficheros de datos comunes a Node y a Rust (`recursos/*.json`), incrustados al compilar.
//!
//! Qué se incrusta y qué se lee del disco:
//! - El GENOMA (`recursos/adn.json`) se lee del disco en cada uso ([`crate::adn`]): la regla del
//!   proyecto es que editarlo lo reemplaza sin recompilar.
//! - El resto (marcadores del bloque semilla, agentes sin CLAUDE.md, esquema de los diales del
//!   hook, catálogo de variables de entorno y perfiles de cliente) se INCRUSTA con `include_str!`. Son datos que
//!   cambian con la versión del producto, no con el gusto del usuario, y el ejecutable debe
//!   funcionar suelto (instalado sin el repositorio al lado, como en la etapa 5): leerlos del
//!   disco añadiría un modo de fallo (fichero ausente o editado a medias) a cada hook, que corre
//!   en cada turno y jamás debe romper al cliente. La fuente sigue siendo UNA: el mismo fichero
//!   que carga Node; una prueba compara lo incrustado con lo que Node expone.
//!
//! Cada fichero se interpreta una sola vez por proceso (`OnceLock`) con el lector JSON propio.
//!
//! Además de los JSON, el ejecutable lleva incrustados dos textos de producto que antes se leían
//! del repositorio y por eso faltaban en una instalación sin él: las reglas de arranque del carril
//! PULL ([`reglas_del_agente`]) y los skills de producto servidos como prompts MCP ([`skills`]).
//! Misma regla que el resto: UNA fuente (los ficheros del repositorio, `include_str!`), sin
//! sustituto en disco, y quien los necesita se los pide a este módulo.
//!
//! Puerta pública: [`Fichero`], [`datos`], [`reglas_del_agente`], [`instrucciones_de_repaso`],
//! [`skills`].

use crate::error::ErrorRecursos;
use crate::json::{leer, Valor};
use std::sync::OnceLock;

/// Un fichero de datos incrustado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fichero {
    /// `recursos/bloque-semilla.json`.
    BloqueSemilla,
    /// `recursos/agentes.json`.
    Agentes,
    /// `recursos/hook-config.json`.
    HookConfig,
    /// `recursos/env-catalog.json`.
    CatalogoEnv,
    /// `recursos/perfiles-cliente.json`.
    PerfilesCliente,
    /// `recursos/herramientas.json`: las herramientas MCP que anuncia el demonio (`admin.tools`).
    Herramientas,
}

impl Fichero {
    /// Nombre del fichero bajo `recursos/`.
    pub fn nombre(self) -> &'static str {
        match self {
            Fichero::BloqueSemilla => "bloque-semilla.json",
            Fichero::Agentes => "agentes.json",
            Fichero::HookConfig => "hook-config.json",
            Fichero::CatalogoEnv => "env-catalog.json",
            Fichero::PerfilesCliente => "perfiles-cliente.json",
            Fichero::Herramientas => "herramientas.json",
        }
    }

    fn texto(self) -> &'static str {
        match self {
            Fichero::BloqueSemilla => include_str!("../../recursos/bloque-semilla.json"),
            Fichero::Agentes => include_str!("../../recursos/agentes.json"),
            Fichero::HookConfig => include_str!("../../recursos/hook-config.json"),
            Fichero::CatalogoEnv => include_str!("../../recursos/env-catalog.json"),
            Fichero::PerfilesCliente => include_str!("../../recursos/perfiles-cliente.json"),
            Fichero::Herramientas => include_str!("../../recursos/herramientas.json"),
        }
    }

    fn celda(self) -> &'static OnceLock<Result<Valor, ErrorRecursos>> {
        static BLOQUE: OnceLock<Result<Valor, ErrorRecursos>> = OnceLock::new();
        static AGENTES: OnceLock<Result<Valor, ErrorRecursos>> = OnceLock::new();
        static HOOK: OnceLock<Result<Valor, ErrorRecursos>> = OnceLock::new();
        static ENV: OnceLock<Result<Valor, ErrorRecursos>> = OnceLock::new();
        static PERFILES: OnceLock<Result<Valor, ErrorRecursos>> = OnceLock::new();
        static HERRAMIENTAS: OnceLock<Result<Valor, ErrorRecursos>> = OnceLock::new();
        match self {
            Fichero::BloqueSemilla => &BLOQUE,
            Fichero::Agentes => &AGENTES,
            Fichero::HookConfig => &HOOK,
            Fichero::CatalogoEnv => &ENV,
            Fichero::PerfilesCliente => &PERFILES,
            Fichero::Herramientas => &HERRAMIENTAS,
        }
    }
}

/// Contenido interpretado de un fichero de datos (se parsea la primera vez y se reutiliza).
///
/// # Errors
///
/// [`ErrorRecursos`] si el fichero incrustado no es JSON válido.
pub fn datos(fichero: Fichero) -> Result<&'static Valor, ErrorRecursos> {
    fichero
        .celda()
        .get_or_init(|| {
            leer(fichero.texto()).map_err(|e| ErrorRecursos {
                fichero: fichero.nombre(),
                detalle: e.to_string(),
            })
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Fin de línea canónico (LF): `include_str!` toma el fichero tal como lo deja el `autocrlf` de
/// la máquina que compila, y lo que el ejecutable escribe o sirve (`AGENTS.md`, prompts) no debe
/// depender de ella.
fn en_lf(crudo: &str) -> String {
    crudo.replace("\r\n", "\n")
}

/// Reglas de arranque del carril PULL (`docs/universal-agent-rules.md`), base de `AGENTS.md` y
/// `GEMINI.md`, con fin de línea LF. Incrustadas para que una instalación sin repositorio no
/// degrade a la versión condensada del `CLAUDE.md`.
pub fn reglas_del_agente() -> &'static str {
    static REGLAS: OnceLock<String> = OnceLock::new();
    REGLAS.get_or_init(|| en_lf(include_str!("../../docs/universal-agent-rules.md")))
}

/// Instrucciones del repaso de preferencias (`recursos/repaso-preferencias.md`), con fin de línea LF.
/// UN solo texto, igual para cualquier cliente: lo antepone `get_preferences(repaso: true)` y lo
/// cita el procedimiento que devuelve `set_preference` cuando no se la llama con un plan.
pub fn instrucciones_de_repaso() -> &'static str {
    static REPASO: OnceLock<String> = OnceLock::new();
    REPASO.get_or_init(|| en_lf(include_str!("../../recursos/repaso-preferencias.md")))
}

/// Skills de producto: pares (carpeta, contenido íntegro del `SKILL.md` con fin de línea LF),
/// ordenados por carpeta como los descubría `mcp::prompts` en disco. Solo los de producto: los
/// skills de desarrollo interno del repositorio no se incrustan (hoy todas las de `.claude/skills`
/// son de producto).
pub fn skills() -> &'static [(&'static str, String)] {
    static SKILLS: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    SKILLS.get_or_init(|| {
        vec![
            (
                "SLE-minar",
                en_lf(include_str!("../../.claude/skills/SLE-minar/SKILL.md")),
            ),
            (
                "engram-limpia",
                en_lf(include_str!("../../.claude/skills/engram-limpia/SKILL.md")),
            ),
        ]
    })
}

/// Marca que el instalador sustituye, al materializar una orden, por la ruta del ejecutable instalado
/// (la misma que cablean los hooks): el texto incrustado no puede saberla, depende de dónde instale
/// el usuario.
pub const MARCA_EJECUTABLE: &str = "{{EJECUTABLE}}";

/// Órdenes del asistente (`/<nombre>` en Claude Code): pares (carpeta, `SKILL.md` con fin de línea
/// LF) que el instalador materializa y enlaza como las skills, pero que NO se sirven como prompt
/// MCP: llaman al ejecutable de esta máquina por la ruta de [`MARCA_EJECUTABLE`], que solo se
/// resuelve al instalar. Viven en `recursos/ordenes/`.
pub fn ordenes() -> &'static [(&'static str, String)] {
    static ORDENES: OnceLock<Vec<(&'static str, String)>> = OnceLock::new();
    ORDENES.get_or_init(|| {
        vec![(
            "engram-panel",
            en_lf(include_str!("../../recursos/ordenes/engram-panel/SKILL.md")),
        )]
    })
}

/// Todo lo que el instalador deja en `~/.claude/skills`: las skills de producto y las órdenes.
/// Único dueño de esa unión, para que plan, materialización y retirada no diverjan.
pub fn skills_instalables() -> Vec<(&'static str, &'static str)> {
    skills()
        .iter()
        .chain(ordenes())
        .map(|(nombre, contenido)| (*nombre, contenido.as_str()))
        .collect()
}

/// Error de forma: un campo esperado falta o tiene otro tipo.
pub fn forma(fichero: Fichero, detalle: impl Into<String>) -> ErrorRecursos {
    ErrorRecursos {
        fichero: fichero.nombre(),
        detalle: detalle.into(),
    }
}
