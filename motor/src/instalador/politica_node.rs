//! Qué se hace con cada sitio que sigue arrancando la 4.x (Node) y con qué palabras se dice: dueño
//! único de la regla y de sus textos, que usan el plan del instalador, su cierre y la salud.
//!
//! La regla (decisiones de diseño del traslado):
//! - Solo se cambia algo que arranca la 4.x TRASLADADA (el origen, según el sello: [`Origen`]). Lo
//!   de otra 4.x puede seguir en uso: se avisa y no se toca. Sin sello, todo es aviso.
//! - Nada dentro de la carpeta de la 4.x (el traslado no la modifica nunca).
//! - El `.mcp.json` de un proyecto se sustituye en sitio; el ámbito local de Claude Code vive en
//!   `~/.claude.json`, que el instalador no escribe nunca: se da la orden exacta.
//! - Los hooks de un proyecto se quitan solo si los de la 5.0 están a nivel de usuario: nunca dos
//!   juegos para el mismo evento, y nunca un proyecto sin ninguno.
//! - Lo que ya atiende otro paso del instalador (registro MCP de usuario, Antigravity) no se repite.
//! - Lo que el instalador no sabe editar (ajustes de VS Code) solo se avisa.
//!
//! Una entrada leída solo como texto (sin saber bajo qué clave estaba) cuenta solo si apunta al
//! origen: un `src/server.js` cualquiera podría ser de otro proyecto.
//!
//! Puerta pública: [`Trato`], [`Motivo`], [`ContextoPlan`], [`Pendiente`], [`clasificar`],
//! [`planificar`], [`pendientes`], [`describir`].

use super::accion::{Accion, Efecto, Tipo};
use super::clientes_mcp::{ruta_corta, FormatoFichero, TratoCliente};
use super::entorno::Entorno;
use super::estilo_ruta::norm_path;
use super::inventario_node::{Ilegible, Inventario, Lugar, Rastro};
use super::orden_en_path::orden;
use super::origen::Origen;
use crate::json::{escribir, Valor};
use std::collections::HashSet;

/// Qué se hace con un rastro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trato {
    /// Se cambia la entrada por la de esta instalación, en sitio.
    Sustituir,
    /// Se quitan del fichero los hooks del origen.
    QuitarHooks,
    /// Lo atiende otro paso del instalador (y la salud ya lo audita aparte).
    PorSuPaso,
    /// No se toca: se dice por qué y qué hacer.
    Manual(Motivo),
}

/// Por qué un sitio que usa la 4.x no se cambia solo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Motivo {
    /// Arranca otra 4.x, no la trasladada.
    OtraInstalacion,
    /// Ámbito local de Claude Code (vive en `~/.claude.json`).
    AmbitoLocal,
    /// El fichero no se puede leer (la causa) y menciona el origen.
    Ilegible(String),
    /// Cliente que el instalador no edita.
    SoloAvisar,
    /// El sitio está dentro de la carpeta de la 4.x: solo se avisa en el plan, no es un pendiente.
    DentroDeLaCuatro,
    /// Esta instalación no tiene sello del traslado.
    SinTraslado,
    /// Hooks del origen cuando los de la 5.0 no están a nivel de usuario.
    HooksSinUsuario,
    /// Ajustes de VS Code de un proyecto.
    AjustesVscode,
}

impl Motivo {
    /// ¿Deja el sitio arrancando la 4.x de ORIGEN sin que el instalador pueda cambiarlo? Es lo que
    /// convierte una instalación en «quedan clientes en la 4.x» (código de salida 1). Lo demás es
    /// aviso: otra 4.x, la propia carpeta de la 4.x, sin sello o un fichero que no se edita.
    fn bloquea(&self) -> bool {
        match self {
            Motivo::AmbitoLocal
            | Motivo::Ilegible(_)
            | Motivo::SoloAvisar
            | Motivo::HooksSinUsuario => true,
            Motivo::OtraInstalacion
            | Motivo::DentroDeLaCuatro
            | Motivo::SinTraslado
            | Motivo::AjustesVscode => false,
        }
    }
}

/// Lo que la política necesita saber del plan en curso.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContextoPlan {
    /// ¿Están (o van a estar) los hooks de la 5.0 a nivel de usuario?
    pub hooks_de_usuario: bool,
    /// Ficheros que ya atiende otro paso (el `.mcp.json` del workspace, el destino de los hooks…):
    /// no se planifican dos veces.
    pub ya_cubiertos: Vec<String>,
    /// Raíz de ESTA instalación. Una entrada en forma Node que apunta a ella no es «una 4.x»: es la
    /// propia instalación con su forma vieja (una 4.x actualizada en su misma carpeta), y de eso se
    /// ocupan la migración de siempre (hooks, `.mcp.json`) y la comprobación `hooks_migrar` de la
    /// salud. Tratarla aquí la anunciaría como «una 4.x no trasladada».
    pub raiz_propia: String,
}

impl ContextoPlan {
    fn cubre(&self, ruta: &str) -> bool {
        let r = norm_path(ruta);
        self.ya_cubiertos.iter().any(|c| norm_path(c) == r)
    }
}

/// Un sitio que sigue arrancando la 4.x.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pendiente {
    /// El fichero.
    pub ruta: String,
    /// Qué es, para el usuario.
    pub que: String,
    /// ¿Lo arregla repetir `engram instalar --apply`?
    pub reparable: bool,
    /// ¿Arranca la 4.x de origen? (Ver [`Motivo`]: es lo que fija el código de salida.)
    pub bloquea: bool,
}

/// Decide qué se hace con un rastro.
pub fn clasificar(r: &Rastro, origen: Option<&Origen>, hooks_de_usuario: bool) -> Trato {
    let por_su_paso = match r.lugar {
        Lugar::McpUsuario | Lugar::HooksAntigravity => true,
        Lugar::Cliente(c) => c.trato == TratoCliente::SustituirCualquiera,
        Lugar::McpProyecto | Lugar::McpLocal | Lugar::VscodeProyecto | Lugar::AjustesClaude => {
            false
        }
    };
    if por_su_paso {
        return Trato::PorSuPaso;
    }
    let Some(o) = origen else {
        return Trato::Manual(Motivo::SinTraslado);
    };
    if !o.es(&r.raiz) {
        return Trato::Manual(Motivo::OtraInstalacion);
    }
    if r.carpeta.as_deref().is_some_and(|c| o.contiene(c)) || o.contiene(&r.ruta) {
        return Trato::Manual(Motivo::DentroDeLaCuatro);
    }
    match r.lugar {
        Lugar::McpProyecto if r.de_engram => Trato::Sustituir,
        Lugar::Cliente(c) if r.de_engram && c.trato == TratoCliente::SustituirOrigen => {
            Trato::Sustituir
        }
        Lugar::McpLocal => Trato::Manual(Motivo::AmbitoLocal),
        Lugar::VscodeProyecto => Trato::Manual(Motivo::AjustesVscode),
        Lugar::AjustesClaude if hooks_de_usuario => Trato::QuitarHooks,
        Lugar::AjustesClaude => Trato::Manual(Motivo::HooksSinUsuario),
        Lugar::McpProyecto | Lugar::McpUsuario | Lugar::HooksAntigravity | Lugar::Cliente(_) => {
            Trato::Manual(Motivo::SoloAvisar)
        }
    }
}

/// ¿Cuenta el rastro? Uno leído solo como texto, solo si apunta al origen (ver la cabecera); uno de
/// esta misma instalación, nunca ([`ContextoPlan::raiz_propia`]); uno que ya atiende otro paso,
/// tampoco.
fn cuenta(r: &Rastro, origen: Option<&Origen>, cx: &ContextoPlan) -> bool {
    let propia = !cx.raiz_propia.is_empty() && Origen::de_raiz(&cx.raiz_propia).es(&r.raiz);
    (r.de_engram || origen.is_some_and(|o| o.es(&r.raiz))) && !propia && !cx.cubre(&r.ruta)
}

/// ¿Menciona el fichero ilegible el origen? Sin origen no se sabe de quién es lo que menciona.
fn menciona(i: &Ilegible, origen: Option<&Origen>) -> bool {
    origen.is_some_and(|o| i.raices.iter().any(|r| o.es(r)))
}

/// Qué se hace con un fichero ilegible: `None` si no cuenta (no menciona el origen o ya lo atiende
/// otro paso); si no, el motivo. Dueño único para el plan y los pendientes.
///
/// Causa raíz (9): los rastros dentro de la carpeta de la 4.x tenían su excepción
/// ([`Motivo::DentroDeLaCuatro`]) y los ilegibles no: un fichero roto DENTRO del origen (su propio
/// `.mcp.json`, sus ajustes) bloqueaba la instalación y avisaba en la salud para siempre, aunque el
/// traslado promete no tocar esa carpeta. Ahora recibe la misma excepción: aviso en el plan, ni
/// bloquea ni cuenta como pendiente.
fn trato_ilegible(i: &Ilegible, origen: Option<&Origen>, cx: &ContextoPlan) -> Option<Motivo> {
    if !menciona(i, origen) || cx.cubre(&i.ruta) {
        return None;
    }
    if origen.is_some_and(|o| o.contiene(&i.ruta)) {
        return Some(Motivo::DentroDeLaCuatro);
    }
    Some(Motivo::Ilegible(i.causa.clone()))
}

/// Qué es el sitio, para el usuario.
fn que(r: &Rastro) -> String {
    let carpeta = r.carpeta.as_deref().unwrap_or("");
    match r.lugar {
        Lugar::McpProyecto => format!("servidor MCP del proyecto {carpeta}"),
        Lugar::McpLocal => format!("servidor MCP local de Claude Code en {carpeta}"),
        Lugar::McpUsuario => "servidor MCP de usuario de Claude Code".to_string(),
        Lugar::VscodeProyecto => format!("ajustes de VS Code de {carpeta}"),
        Lugar::AjustesClaude if r.carpeta.is_some() => {
            format!("hooks de Claude Code del proyecto {carpeta}")
        }
        Lugar::AjustesClaude => "hooks de Claude Code de usuario".to_string(),
        Lugar::HooksAntigravity => "hooks de Antigravity".to_string(),
        Lugar::Cliente(c) => c.nombre.to_string(),
    }
}

/// La entrada de esta instalación (`exe`) tal como la escribiría el usuario en el fichero de `r`:
/// JSON (con `"type": "stdio"` en VS Code, el único JSONC de la tabla, cuyo esquema lo pide) o TOML
/// (cadena literal entre comillas simples: las barras de Windows no se escapan).
fn fragmento(r: &Rastro, exe: &str) -> String {
    let formato = match r.lugar {
        Lugar::Cliente(c) => c.formato,
        _ => FormatoFichero::Json,
    };
    let exe_json = escribir(&Valor::Texto(exe.to_string())).unwrap_or_default();
    match formato {
        FormatoFichero::Json => {
            format!(r#""engram": {{ "command": {exe_json}, "args": ["mcp"] }}"#)
        }
        FormatoFichero::Jsonc => {
            format!(r#""engram": {{ "type": "stdio", "command": {exe_json}, "args": ["mcp"] }}"#)
        }
        FormatoFichero::Toml => {
            format!("\n[mcp_servers.engram]\ncommand = '{exe}'\nargs = [\"mcp\"]")
        }
    }
}

/// El texto de un motivo para el rastro `r`, dicho para la instalación de `entorno`.
fn texto_motivo(m: &Motivo, r: &Rastro, entorno: &Entorno) -> String {
    let raiz = &r.raiz;
    match m {
        Motivo::OtraInstalacion => format!("arranca otra instalación 4.x ({raiz}) que no es la trasladada: no se toca. Si ya no la usas, quita esa entrada «engram»."),
        Motivo::AmbitoLocal => format!("en {} Claude Code arranca la 4.x en lugar de la 5.0 (esta entrada manda sobre la de usuario). El instalador no edita ~/.claude.json: abre un terminal en esa carpeta y ejecuta  claude mcp remove engram --scope local", r.carpeta.as_deref().unwrap_or("")),
        Motivo::Ilegible(causa) => texto_ilegible(causa, raiz, entorno),
        Motivo::SoloAvisar => format!("{} sigue arrancando la 4.x ({raiz}). El instalador no modifica este fichero: deja la entrada «engram» así: {}", que(r), fragmento(r, &entorno.ejecutable_instalado())),
        Motivo::DentroDeLaCuatro => texto_dentro(raiz),
        Motivo::HooksSinUsuario => format!("estos hooks lanzan la 4.x ({raiz}) y los de la 5.0 no están a nivel de usuario, así que no se quitan solos: reinstala eligiendo ámbito global o quita a mano los que contienen \"{raiz}/bin/hook-\"."),
        Motivo::AjustesVscode => format!("estos ajustes de VS Code arrancan la 4.x ({raiz}): quita la entrada «engram» de «claude.mcp.servers»."),
        Motivo::SinTraslado => format!("apunta a la 4.x ({raiz}), pero esta instalación no registra haberla trasladado: no se toca. Si ya no la usas, quita esa entrada."),
    }
}

/// Texto de un sitio dentro de la carpeta de la 4.x `raiz`.
fn texto_dentro(raiz: &str) -> String {
    format!("esta carpeta está dentro de la 4.x ({raiz}), que el traslado no modifica: si abres aquí tu cliente seguirá arrancando la 4.x. Bórrala cuando ya no la necesites.")
}

/// Texto de un fichero ilegible que menciona la 4.x `raiz`.
fn texto_ilegible(causa: &str, raiz: &str, entorno: &Entorno) -> String {
    format!("no se puede leer ({causa}) y menciona la 4.x ({raiz}): no se toca. Arréglalo o quita la entrada «engram» y repite {}.", orden(entorno, "instalar --apply"))
}

/// Título de un aviso.
fn titulo_aviso(que: &str) -> String {
    format!("Sigue usando la 4.x: {que}")
}

/// La acción que cambia el fichero del rastro `r` (del origen `o`).
fn accion_de_escritura(entorno: &Entorno, r: &Rastro, o: &Origen, trato: &Trato) -> Accion {
    let raiz4x = o.raiz();
    if *trato == Trato::QuitarHooks {
        return Accion {
            titulo: "Hooks de la 4.x en un proyecto (Claude Code)".to_string(),
            ruta: r.ruta.clone(),
            tipo: Tipo::Fusionar,
            descripcion: format!("quitar los hooks que lanzan la 4.x ({raiz4x}/bin/hook-*.js): los de la 5.0 ya están a nivel de usuario y con los dos juegos cada evento correría dos veces; la línea de estado de la 4.x pasa a la 5.0; lo demás no se toca (copia previa .bak-<fecha>)"),
            efecto: Efecto::HooksNodeProyecto {
                ruta: r.ruta.clone(),
                origen: raiz4x.to_string(),
            },
        };
    }
    let (titulo, clave) = match r.lugar {
        Lugar::Cliente(c) => (
            format!(
                "Servidor MCP de {} ({})",
                c.nombre,
                ruta_corta(&entorno.home, &r.ruta)
            ),
            c.clave,
        ),
        _ => (
            "Servidor MCP de un proyecto (.mcp.json)".to_string(),
            "mcpServers",
        ),
    };
    Accion {
        titulo,
        ruta: r.ruta.clone(),
        tipo: Tipo::Fusionar,
        descripcion: format!("sigue arrancando la 4.x (Node) de {raiz4x}: se cambia la entrada «engram» por {} mcp y se quitan del env MCP_MEMORY_DB y las rutas de la 4.x; no se crea nada y el resto del fichero no se toca (copia previa .bak-<fecha>)", entorno.ejecutable_instalado()),
        efecto: Efecto::McpCliente {
            ruta: r.ruta.clone(),
            clave,
            origen: raiz4x.to_string(),
        },
    }
}

/// Las acciones del plan: una que escribe por fichero (sustituir o quitar hooks) y un aviso por
/// cada sitio que no se cambia solo. Lo que cubre otro paso no se repite.
pub fn planificar(
    entorno: &Entorno,
    inventario: &Inventario,
    origen: Option<&Origen>,
    cx: &ContextoPlan,
) -> Vec<Accion> {
    let mut acciones = Vec::new();
    let mut vistos = HashSet::new();
    for r in &inventario.rastros {
        if !cuenta(r, origen, cx) {
            continue;
        }
        match (clasificar(r, origen, cx.hooks_de_usuario), origen) {
            (Trato::PorSuPaso, _) => {}
            (t @ (Trato::Sustituir | Trato::QuitarHooks), Some(o)) => {
                if vistos.insert(norm_path(&r.ruta)) {
                    acciones.push(accion_de_escritura(entorno, r, o, &t));
                }
            }
            (Trato::Manual(m), _) => {
                let texto = texto_motivo(&m, r, entorno);
                if vistos.insert(format!("{}\n{texto}", norm_path(&r.ruta))) {
                    acciones.push(aviso(&que(r), &r.ruta, &texto));
                }
            }
            (Trato::Sustituir | Trato::QuitarHooks, None) => {}
        }
    }
    let raiz = origen.map(Origen::raiz).unwrap_or_default();
    for i in &inventario.ilegibles {
        let texto = match trato_ilegible(i, origen, cx) {
            None => continue,
            Some(Motivo::Ilegible(causa)) => texto_ilegible(&causa, raiz, entorno),
            Some(_) => texto_dentro(raiz),
        };
        acciones.push(aviso(QUE_ILEGIBLE, &i.ruta, &texto));
    }
    acciones
}

/// Qué es un fichero ilegible, para el usuario.
const QUE_ILEGIBLE: &str = "un fichero que no se puede leer";

/// Un aviso «revisar a mano» de un sitio que sigue usando la 4.x.
fn aviso(que: &str, ruta: &str, texto: &str) -> Accion {
    Accion {
        efecto: Efecto::AvisoNode,
        ..Accion::manual(&titulo_aviso(que), ruta, texto)
    }
}

/// La lista de sitios para el usuario: `ruta (qué)` separados por `; `. Una sola forma para el
/// cierre del instalador y la salud.
pub fn describir(pendientes: &[Pendiente]) -> String {
    pendientes
        .iter()
        .map(|p| format!("{} ({})", p.ruta, p.que))
        .collect::<Vec<_>>()
        .join("; ")
}

/// Los sitios que siguen arrancando la 4.x, uno por fichero y carpeta (el ámbito local de dos
/// proyectos son dos sitios del mismo fichero). Lo que cubre otro paso no cuenta.
pub fn pendientes(
    inventario: &Inventario,
    origen: Option<&Origen>,
    cx: &ContextoPlan,
) -> Vec<Pendiente> {
    let mut lista: Vec<Pendiente> = Vec::new();
    // En paralelo a `lista`: el sitio (fichero y carpeta) de cada pendiente.
    let mut sitios: Vec<(String, String)> = Vec::new();
    for r in &inventario.rastros {
        if !cuenta(r, origen, cx) {
            continue;
        }
        let trato = clasificar(r, origen, cx.hooks_de_usuario);
        let del_origen = origen.is_some_and(|o| o.es(&r.raiz));
        let (reparable, bloquea) = match &trato {
            Trato::PorSuPaso => continue,
            // Misma excepción que los ilegibles (ver `trato_ilegible`): un sitio dentro de la
            // carpeta de la 4.x solo se avisa en el plan. Causa raíz: como pendiente no bloqueante
            // el cierre del instalador («Quedan N sitio(s)…») y la salud lo repetían para siempre
            // sobre una carpeta que el traslado promete no tocar y que el usuario no puede
            // «arreglar» sin borrarla.
            Trato::Manual(Motivo::DentroDeLaCuatro) => continue,
            Trato::Sustituir | Trato::QuitarHooks => (true, del_origen),
            Trato::Manual(m) => (false, del_origen && m.bloquea()),
        };
        let sitio = (
            norm_path(&r.ruta),
            r.carpeta.as_deref().map(norm_path).unwrap_or_default(),
        );
        match sitios
            .iter()
            .position(|s| *s == sitio)
            .and_then(|i| lista.get_mut(i))
        {
            Some(p) => {
                p.reparable |= reparable;
                p.bloquea |= bloquea;
            }
            None => {
                sitios.push(sitio);
                lista.push(Pendiente {
                    ruta: r.ruta.clone(),
                    que: que(r),
                    reparable,
                    bloquea,
                });
            }
        }
    }
    for i in &inventario.ilegibles {
        // Dentro de la 4.x solo se avisa en el plan: no es un pendiente (ver `trato_ilegible`).
        if matches!(trato_ilegible(i, origen, cx), Some(Motivo::Ilegible(_))) {
            lista.push(Pendiente {
                ruta: i.ruta.clone(),
                que: QUE_ILEGIBLE.to_string(),
                reparable: false,
                bloquea: true,
            });
        }
    }
    lista
}
