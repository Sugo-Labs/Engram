//! Datos que el usuario aporta al instalador (o sus valores por defecto en modo no interactivo).

/// Ámbito de registro de los hooks de Claude Code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ambito {
    /// `~/.claude/settings.json`: Engram activo en TODOS los proyectos (memoria transversal).
    Global,
    /// `<workspace>/.claude/settings.json`: solo en ese workspace.
    Proyecto,
}

impl Ambito {
    /// Nombre tal cual aparece en el título de la acción (`global` o `project`).
    pub fn nombre(self) -> &'static str {
        match self {
            Ambito::Global => "global",
            Ambito::Proyecto => "project",
        }
    }
}

/// Entradas del instalador.
#[derive(Debug, Clone)]
pub struct Entradas {
    /// Workspace donde se instala el cableado de proyecto.
    pub workspace: String,
    /// Temas frecuentes (vacío = los de por defecto).
    pub topics: String,
    /// Clave de API (solo para clientes que no son Claude Code).
    pub api_key: Option<String>,
    /// Ámbito de los hooks de Claude Code.
    pub ambito: Ambito,
    /// Opt-in del bloque SLE en el `AGENTS.md` del workspace aunque Antigravity ya reciba las
    /// mismas reglas por `~/.gemini/GEMINI.md` (`--agents-md` o `ENGRAM_AGENTS_MD=1`).
    pub agents_md: bool,
}
