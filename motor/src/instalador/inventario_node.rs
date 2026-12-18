//! Inventario de solo LECTURA de las entradas de Engram que siguen en forma Node (la 4.x): dónde
//! están, de qué carpeta habla cada una y qué ficheros no se pudieron leer.
//!
//! Por qué un recorrido único: el relevo lo usa para encontrar la 4.x (dónde apuntan los clientes),
//! el instalador para pasar a la 5.0 lo que aún arranca la 4.x trasladada y la salud para avisar de
//! lo que quede. Con tres recorridos distintos, un cliente visto por uno y no por otro dejaría un
//! hueco: el relevo encontraría la 4.x por una entrada que el instalador luego no tocaría ni la
//! salud avisaría. Aquí no se decide qué hacer con cada entrada (eso es de `politica_node`), ni se
//! valida que la carpeta sea de verdad una 4.x (eso es de `relevo::hallazgo`): solo se mira.
//!
//! Qué se mira y en qué orden (el orden decide el de las raíces candidatas del relevo):
//! 1. Cada carpeta del alcance (la de trabajo y la de lanzamiento): su `.mcp.json`, sus ajustes de
//!    VS Code (`claude.mcp.servers`) y los ajustes de Claude Code (el global, el del proyecto y el
//!    local: hooks y `statusLine`).
//! 2. El registro MCP de usuario de `~/.claude.json`, el servidor MCP de Antigravity y su
//!    `hooks.json`.
//! 3. Los proyectos que conoce Claude Code (`projects`): los mismos ficheros que en 1 y su ámbito
//!    local (`projects.<carpeta>.mcpServers`).
//! 4. Los demás clientes de la tabla ([`super::clientes_mcp::CLIENTES`]: Cursor, Gemini CLI, Claude
//!    Desktop, Windsurf, VS Code de usuario, Codex), en todas sus rutas posibles. El TOML de Codex
//!    y el JSON que no se interpreta de un cliente que solo se detecta (VS Code admite comentarios)
//!    se leen como texto: sus rastros llevan `de_engram` falso.
//!
//! En los ajustes de VS Code de un proyecto, `${workspaceFolder}` se traduce a la carpeta de ese
//! proyecto antes de fijar la raíz ([`super::vscode::con_carpeta_de_trabajo`]).
//!
//! Cada fichero se lee una vez aunque lo nombren dos caminos (el directorio personal puede ser a la
//! vez un proyecto). En los servidores MCP se miran las claves `engram` y la del nombre anterior
//! (`miura-recall`). Un fichero que no se puede interpretar no es un fallo: queda en
//! [`Inventario::ilegibles`] con las raíces que se le leen como texto
//! ([`raices_node_en_texto`]). No se recorre el disco ni se escribe nada.
//!
//! Puerta pública: [`Alcance`], [`Lugar`], [`Rastro`], [`Ilegible`], [`Inventario`],
//! [`inventariar`].

use super::clientes_mcp::{rutas, ClienteMcp, FormatoFichero, TratoCliente, ANTIGRAVITY, CLIENTES};
use super::entorno::Entorno;
use super::estilo_ruta::norm_path;
use super::hooks_antigravity::{recoger_ordenes, ruta_hooks_en, CLAVE_BLOQUE};
use super::hooks_claude::rutas_de_ajustes_en;
use super::mcp::{leer_claude_json, ruta_claude_json_en, ruta_mcp_json_en, CLAVE_ANTIGUA};
use super::mcp_antigravity::ruta_mcp_config_en;
use super::ordenes_propias::{
    raices_node_en_texto, raiz_node_de_orden, raiz_node_de_servidor, CLAVE_SERVIDOR_MCP,
};
use super::proyectos_claude::de_json;
use super::respaldo::{examinar_json, leer_texto_laxo, Examen};
use super::vscode::{ajustes_en, con_carpeta_de_trabajo, CLAVE_SERVIDORES};
use crate::json::{Objeto, Valor};
use crate::rutas::VARIABLE_BD;
use crate::tuberia::Plataforma;
use std::collections::HashSet;
use std::path::PathBuf;

/// Dónde se mira: datos ya conocidos por quien llama (el instalador los saca de su entorno y la
/// salud de su mundo), para que el recorrido sea el mismo para los dos.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alcance {
    /// Plataforma de las rutas.
    pub plataforma: Plataforma,
    /// Directorio personal.
    pub home: String,
    /// Carpeta de datos de aplicación de Windows (`APPDATA`), si se conoce.
    pub appdata: Option<String>,
    /// Carpetas de proyecto que se miran antes que las de `projects`.
    pub carpetas: Vec<String>,
}

impl Alcance {
    /// El alcance del instalador: su directorio personal y sus dos carpetas (la de trabajo y la de
    /// lanzamiento, que en el relevo no coinciden).
    pub fn de_entorno(e: &Entorno) -> Alcance {
        let mut carpetas = vec![e.cwd.clone()];
        if norm_path(&e.cwd_origen) != norm_path(&e.cwd) {
            carpetas.push(e.cwd_origen.clone());
        }
        Alcance {
            plataforma: e.plataforma,
            home: e.home.clone(),
            appdata: e.variable("APPDATA").map(str::to_string),
            carpetas,
        }
    }
}

/// Dónde está una entrada.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lugar {
    /// `mcpServers` del `.mcp.json` de un proyecto.
    McpProyecto,
    /// Ámbito local de Claude Code: `projects.<carpeta>.mcpServers` de `~/.claude.json`.
    McpLocal,
    /// Registro de usuario de Claude Code: `mcpServers` de `~/.claude.json`.
    McpUsuario,
    /// `claude.mcp.servers` de los ajustes de VS Code de un proyecto.
    VscodeProyecto,
    /// Hooks o `statusLine` de unos ajustes de Claude Code.
    AjustesClaude,
    /// Bloque de Engram del `hooks.json` de Antigravity.
    HooksAntigravity,
    /// El fichero de servidores de un cliente de la tabla (Antigravity, Cursor…).
    Cliente(&'static ClienteMcp),
}

/// Una entrada de Engram en forma Node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rastro {
    /// Dónde está.
    pub lugar: Lugar,
    /// Fichero que la contiene.
    pub ruta: String,
    /// Carpeta de proyecto a la que pertenece; `None` si es de usuario.
    pub carpeta: Option<String>,
    /// Raíz de la 4.x a la que apunta.
    pub raiz: String,
    /// ¿Se reconoció como entrada de Engram por su forma (clave, orden)? `false` si solo se leyó
    /// como texto: entonces no se sabe bajo qué clave estaba.
    pub de_engram: bool,
    /// `MCP_MEMORY_DB` que la entrada de servidor MCP pasa en su `env`, tal cual (`None` si no la
    /// pasa o la entrada no se leyó como JSON). La 4.x antepone el entorno a su `.env`, así que esa
    /// es la base que usa ese cliente: el relevo, que solo lee el `.env`, copiaría otra.
    pub base_en_env: Option<String>,
}

/// Un fichero que no se pudo interpretar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ilegible {
    /// El fichero.
    pub ruta: String,
    /// Por qué no se pudo leer.
    pub causa: String,
    /// Raíces de la 4.x que menciona su texto.
    pub raices: Vec<String>,
}

/// Lo encontrado.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inventario {
    /// Entradas en forma Node, en orden de recorrido y sin repetir (fichero, carpeta y raíz).
    pub rastros: Vec<Rastro>,
    /// Ficheros que no se pudieron interpretar.
    pub ilegibles: Vec<Ilegible>,
}

impl Inventario {
    /// Las raíces a las que apuntan las entradas, sin repetir (la misma carpeta con otra grafía o
    /// mayúsculas cuenta una vez) y en el orden en que se encontraron, primero las de las entradas
    /// y después las que mencionan los ficheros ilegibles: las pistas del relevo (que valida cada
    /// una contra el disco, así que una mención suelta no cuela una carpeta cualquiera).
    pub fn raices(&self) -> Vec<PathBuf> {
        let mut vistas = HashSet::new();
        self.rastros
            .iter()
            .map(|r| &r.raiz)
            .chain(self.ilegibles.iter().flat_map(|i| &i.raices))
            .filter(|r| vistas.insert(norm_path(r)))
            .map(PathBuf::from)
            .collect()
    }
}

/// El recorrido en curso: lo encontrado y lo ya visto.
struct Recorrido<'a> {
    alcance: &'a Alcance,
    inventario: Inventario,
    ficheros: HashSet<String>,
    rastros: HashSet<(Lugar, String, String, String)>,
}

/// Lo que hay en un fichero del recorrido.
enum Leido {
    /// Un objeto JSON.
    Objeto(Objeto),
    /// Nada que mirar: ausente, vacío o ya leído.
    Nada,
    /// No se pudo interpretar (la causa).
    Roto(String),
}

impl Recorrido<'_> {
    /// Lo que hay en `ruta`, si no se ha leído ya.
    fn examinar(&mut self, ruta: &str) -> Leido {
        if !self.ficheros.insert(norm_path(ruta)) {
            return Leido::Nada;
        }
        match examinar_json(ruta) {
            Ok(Examen::Objeto(o, _)) => Leido::Objeto(o),
            Ok(Examen::Ausente | Examen::Vacio) => Leido::Nada,
            Err(e) => Leido::Roto(e.to_string()),
        }
    }

    /// El objeto JSON de `ruta` si no se ha leído ya. Ausente o vacío: `None` sin más (la mayoría
    /// de las máquinas no tienen la mayoría de estos ficheros); ilegible: se anota.
    fn leer(&mut self, ruta: &str) -> Option<Objeto> {
        match self.examinar(ruta) {
            Leido::Objeto(o) => Some(o),
            Leido::Nada => None,
            Leido::Roto(causa) => {
                self.ilegible(ruta, causa);
                None
            }
        }
    }

    fn ilegible(&mut self, ruta: &str, causa: String) {
        self.inventario.ilegibles.push(Ilegible {
            ruta: ruta.to_string(),
            causa,
            raices: raices_node_en_texto(&leer_texto_laxo(ruta)),
        });
    }

    /// Anota un rastro sin repetir; `de_engram` es falso si solo se leyó como texto.
    fn anotar_como(
        &mut self,
        lugar: Lugar,
        ruta: &str,
        carpeta: Option<&str>,
        raiz: String,
        de_engram: bool,
        base_en_env: Option<String>,
    ) {
        let clave = (
            lugar,
            norm_path(ruta),
            carpeta.map(norm_path).unwrap_or_default(),
            norm_path(&raiz),
        );
        if self.rastros.insert(clave) {
            self.inventario.rastros.push(Rastro {
                lugar,
                ruta: ruta.to_string(),
                carpeta: carpeta.map(str::to_string),
                raiz,
                de_engram,
                base_en_env,
            });
        }
    }

    fn anotar(&mut self, lugar: Lugar, ruta: &str, carpeta: Option<&str>, raiz: Option<String>) {
        if let Some(raiz) = raiz {
            self.anotar_como(lugar, ruta, carpeta, raiz, true, None);
        }
    }

    /// Las raíces que se leen como TEXTO en `ruta` (un fichero que no se interpreta).
    fn texto(&mut self, lugar: Lugar, ruta: &str) {
        for raiz in raices_node_en_texto(&leer_texto_laxo(ruta)) {
            self.anotar_como(lugar, ruta, None, raiz, false, None);
        }
    }

    /// Las entradas de Engram (clave actual y anterior) de un mapa de servidores MCP, con la base
    /// que pasen en su `env`.
    fn servidores(&mut self, lugar: Lugar, ruta: &str, carpeta: Option<&str>, s: Option<&Valor>) {
        for clave in [CLAVE_SERVIDOR_MCP, CLAVE_ANTIGUA] {
            let entrada = s.and_then(|s| s.campo(clave));
            let Some(raiz) = entrada.and_then(raiz_node_de_servidor) else {
                continue;
            };
            let base = entrada
                .and_then(|e| e.campo("env"))
                .and_then(|e| e.campo(VARIABLE_BD))
                .and_then(Valor::como_texto)
                .map(str::to_string);
            // Solo los ajustes de VS Code de un proyecto expanden `${workspaceFolder}` (ver su
            // dueño): se traduce la raíz ya extraída (la variable es siempre su arranque) y la
            // base del `env`, que usaría la misma variable.
            let (raiz, base) = match (lugar, carpeta) {
                (Lugar::VscodeProyecto, Some(c)) => (
                    con_carpeta_de_trabajo(&raiz, c),
                    base.map(|b| con_carpeta_de_trabajo(&b, c)),
                ),
                _ => (raiz, base),
            };
            self.anotar_como(lugar, ruta, carpeta, raiz, true, base);
        }
    }

    /// Cada orden (`command`) de `valor`, a cualquier profundidad.
    fn ordenes(&mut self, lugar: Lugar, ruta: &str, carpeta: Option<&str>, valor: Option<&Valor>) {
        let mut ordenes = Vec::new();
        if let Some(v) = valor {
            recoger_ordenes(v, &mut ordenes);
        }
        for orden in ordenes {
            self.anotar(lugar, ruta, carpeta, raiz_node_de_orden(orden));
        }
    }

    /// El fichero `ruta` del cliente `c` de la tabla. Un TOML se lee siempre como texto; un JSON que
    /// no se interpreta (o un JSONC con comentarios) también, si es de un cliente que solo se
    /// detecta: no se va a editar y VS Code lo lee sin problema, así que no es «ilegible». El de un
    /// cliente que se edita sí lo es.
    fn cliente(&mut self, c: &'static ClienteMcp, ruta: &str) {
        let lugar = Lugar::Cliente(c);
        if c.formato == FormatoFichero::Toml {
            if self.ficheros.insert(norm_path(ruta)) {
                self.texto(lugar, ruta);
            }
            return;
        }
        match self.examinar(ruta) {
            Leido::Objeto(o) => self.servidores(lugar, ruta, None, o.obtener(c.clave)),
            Leido::Nada => {}
            Leido::Roto(_) if c.trato == TratoCliente::SoloDetectar => self.texto(lugar, ruta),
            Leido::Roto(causa) => self.ilegible(ruta, causa),
        }
    }

    /// Los ficheros de una carpeta de proyecto (ver la cabecera, punto 1).
    fn proyecto(&mut self, carpeta: &str) {
        let pl = self.alcance.plataforma;
        let ruta = ruta_mcp_json_en(pl, carpeta);
        if let Some(o) = self.leer(&ruta) {
            self.servidores(
                Lugar::McpProyecto,
                &ruta,
                Some(carpeta),
                o.obtener("mcpServers"),
            );
        }
        let ruta = ajustes_en(pl, carpeta);
        if let Some(o) = self.leer(&ruta) {
            let s = o.obtener(CLAVE_SERVIDORES);
            self.servidores(Lugar::VscodeProyecto, &ruta, Some(carpeta), s);
        }
        let ajustes = rutas_de_ajustes_en(pl, &self.alcance.home, carpeta);
        let global = ajustes.first().map(|g| norm_path(g)).unwrap_or_default();
        for ruta in ajustes {
            let de = (norm_path(&ruta) != global).then_some(carpeta);
            if let Some(o) = self.leer(&ruta) {
                self.ordenes(Lugar::AjustesClaude, &ruta, de, o.obtener("hooks"));
                self.ordenes(Lugar::AjustesClaude, &ruta, de, o.obtener("statusLine"));
            }
        }
    }
}

/// Recorre el alcance (ver la cabecera). Solo lee.
pub fn inventariar(alcance: &Alcance) -> Inventario {
    let mut r = Recorrido {
        alcance,
        inventario: Inventario::default(),
        ficheros: HashSet::new(),
        rastros: HashSet::new(),
    };
    for carpeta in &alcance.carpetas {
        r.proyecto(carpeta);
    }
    let (pl, home) = (alcance.plataforma, alcance.home.as_str());
    // `~/.claude.json` es estado propio de Claude Code: solo se lee, y una sola vez (puede pesar
    // varios MB y de él salen también los proyectos).
    let claude_json = ruta_claude_json_en(pl, home);
    let json = match leer_claude_json(pl, home) {
        Ok(j) => j,
        Err(()) => {
            r.ilegible(&claude_json, "no es un JSON legible".to_string());
            None
        }
    };
    let usuario = json.as_ref().and_then(|j| j.campo("mcpServers"));
    r.servidores(Lugar::McpUsuario, &claude_json, None, usuario);
    let antigravity = ANTIGRAVITY;
    let ruta = ruta_mcp_config_en(pl, home);
    if let Some(o) = r.leer(&ruta) {
        let s = o.obtener(antigravity.clave);
        r.servidores(Lugar::Cliente(antigravity), &ruta, None, s);
    }
    let ruta = ruta_hooks_en(pl, home);
    if let Some(o) = r.leer(&ruta) {
        r.ordenes(
            Lugar::HooksAntigravity,
            &ruta,
            None,
            o.obtener(CLAVE_BLOQUE),
        );
    }
    let proyectos = json.as_ref().map(de_json).unwrap_or_default();
    for carpeta in &proyectos.carpetas {
        r.proyecto(carpeta);
        let local = proyectos
            .locales
            .iter()
            .find(|(c, _)| c == carpeta)
            .map(|(_, s)| s);
        r.servidores(Lugar::McpLocal, &claude_json, Some(carpeta), local);
    }
    // 4) Los demás clientes de la tabla (el fichero de Antigravity ya está leído y no se repite).
    for c in &CLIENTES {
        for ruta in rutas(c, pl, home, alcance.appdata.as_deref()) {
            r.cliente(c, &ruta);
        }
    }
    r.inventario
}
