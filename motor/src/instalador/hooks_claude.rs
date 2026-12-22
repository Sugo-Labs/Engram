//! Hooks de Claude Code en `settings.json`: qué se cablea, la puerta del «toque en el hombro» y la
//! fusión idempotente y no destructiva.
//!
//! Garantías de la fusión (cada una con su porqué):
//! - Solo se tocan los 12 eventos que Engram gestiona. El patrón de reconocimiento
//!   (`bin/hook-*.js`) es laxo A PROPÓSITO para no depender de la carpeta de instalación, y
//!   aplicado a un evento ajeno podría borrar el hook de OTRA herramienta que tenga un
//!   `bin/hook-algo.js`.
//! - Dos pasadas seguidas dejan el JSON idéntico (el instalador se puede repetir).
//! - Un hook propio en forma vieja (`node …/hook-x.js`) o apuntando a otra carpeta se SUSTITUYE
//!   por el deseado, también dentro de un grupo mixto (hook del usuario + hook nuestro): dejarlo
//!   apuntaría a un guion que ya no existe y fallaría en cada evento. Del usuario solo se
//!   conserva lo que es suyo.
//! - Se reconcilian EN SITIO `timeout`, propiedades extra (`asyncRewake`) y, solo en grupos 100 %
//!   de Engram, el `matcher`: si el deseado cambió (un reflejo movió su momento de disparo) el
//!   arreglo debe llegar a una instalación activa al reinstalar, no solo a las nuevas.
//!
//! Diferencia deliberada con Node: un `settings.json` que no se puede leer, o cuyo campo `hooks` no
//! es un objeto, detiene la acción con un error (ver `respaldo`); Node lo regeneraba desde `{}`.
//!
//! Puerta pública: [`DefinicionHook`], [`DecisionToque`], [`decidir_toque`], [`describir_toque`],
//! [`hooks_claude_code`], [`hooks_vscode`], [`descripcion_plan`], [`planificar`], [`aplicar`],
//! [`fusionar_hooks`], [`migrar_status_line`], [`retirar_hooks`], [`retirar_status_line`],
//! [`planificar_retirada`], [`aplicar_retirada`], [`rutas_de_ajustes`], [`rutas_de_ajustes_en`],
//! [`ruta_settings_local`], [`retirar_hooks_de_origen`], [`hooks_de_usuario_puestos`],
//! [`hay_hooks_de_la_instalacion`].

use super::accion::{Accion, Efecto, Tipo};
use super::contexto::Contexto;
use super::entorno::Entorno;
use super::entradas::Ambito;
use super::error::ErrorInstalador;
use super::estilo_ruta::{norm_path, unir};
use super::hooks_antigravity::recoger_ordenes;
use super::ordenes_propias::{
    es_orden_de_la_instalacion, nombre_de_orden, orden_de_script, reconocer_hook_propio,
    GUION_LINEA_ESTADO,
};
use super::origen::Origen;
use super::respaldo::{
    aplicar_retirada_json, calcular_retirada, escribir_json_con_formato_y_copia, examinar_json,
    leer_objeto_json, Examen,
};
use super::version_claude::detectar_version_claude;
use crate::adn::Adn;
use crate::compat_js::a_cadena_js;
use crate::config::interpretar_bool;
use crate::hooks::transcript::{compara_version, CLAUDE_CODE_MIN_TOQUE};
use crate::hooks::{guardas, herramientas_del_hook};
use crate::json::{Objeto, Valor};
use crate::regex::Regex;
use crate::tuberia::Plataforma;
use std::cmp::Ordering;
use std::sync::OnceLock;

/// Eventos que Engram GESTIONA en Claude Code: los de `buildHookCommands` con el toque encendido.
/// Ningún otro evento del `settings.json` se toca jamás.
pub(crate) const EVENTOS_GESTIONADOS: [&str; 12] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "Stop",
    "StopFailure",
    "SubagentStart",
    "SubagentStop",
    "SessionEnd",
    "PreCompact",
    "PostModelSwitch",
];

/// Timeout (s) por GUION de hook (no por evento: `Stop` lleva dos hooks con timeouts muy
/// distintos). Holgura sobre el timeout interno de cada hook; un timeout largo en un evento de
/// cierre solo alarga el cierre cuando algo va mal. El oído es la excepción deliberada: vive horas
/// esperando la hora del toque y Claude Code lo mata al agotar el timeout (86400 s = 24 h; se
/// vuelve a registrar en el siguiente cierre).
pub fn timeout_de(guion: &str) -> u32 {
    match guion {
        "hook-session-start.js" | "hook-vscode.js" => 30,
        "hook-user-prompt.js" => 15,
        "hook-pretooluse.js" | "hook-posttooluse.js" | "hook-posttoolusefailure.js" => 5,
        "hook-subagent-start.js" => 20,
        "hook-oido.js" => 86400,
        _ => 10,
    }
}

/// Un hook deseado para un evento.
#[derive(Debug, Clone, PartialEq)]
pub struct DefinicionHook {
    /// Guion de Node que ocupaba ese lugar (la clave estable del instalador).
    pub guion: &'static str,
    /// Orden que se escribe en `command`.
    pub orden: String,
    /// Timeout en segundos.
    pub timeout: u32,
    /// Filtro por nombre de herramienta, si procede.
    pub matcher: Option<String>,
    /// Propiedades adicionales del hook (`asyncRewake`).
    pub extra: Vec<(&'static str, Valor)>,
}

impl DefinicionHook {
    /// El objeto JSON de este hook (`type`, `command`, `timeout` y las propiedades extra, en ese
    /// orden). ÚNICO dueño de su forma: el cableado de `settings.json`, el bloque que imprime
    /// `preparar` y el de la guía de VS Code lo piden aquí en vez de montarlo cada uno (M8b-16;
    /// tres constructores del mismo objeto divergían en cuanto se añadía una propiedad).
    pub fn valor_de_hook(&self) -> Valor {
        let mut h = Objeto::new();
        h.insertar("type", Valor::Texto("command".into()));
        h.insertar("command", Valor::Texto(self.orden.clone()));
        h.insertar("timeout", Valor::Numero(f64::from(self.timeout)));
        for (k, v) in &self.extra {
            h.insertar(*k, v.clone());
        }
        Valor::Objeto(h)
    }
}

/// Por qué el toque en el hombro está (des)activado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MotivoToque {
    /// `ENGRAM_WAKE` apagada.
    Apagado,
    /// Claude Code más antiguo que [`CLAUDE_CODE_MIN_TOQUE`].
    VersionInsuficiente,
    /// No se pudo detectar la versión (se presume insuficiente: falla cerrado).
    VersionNoDetectada,
}

/// Decisión sobre los hooks del toque en el hombro.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionToque {
    /// ¿Se cablean?
    pub activo: bool,
    /// Por qué no (vacío si está activo).
    pub motivo: Option<MotivoToque>,
    /// Versión de Claude Code detectada.
    pub version: Option<String>,
}

/// Valor efectivo de `ENGRAM_WAKE`: el del proceso y, si no la fija, el `.env` de la instalación
/// (que es donde la lee el propio oído). Sin esto un `ENGRAM_WAKE=0` puesto en el `.env` apagaría
/// el oído en ejecución pero el instalador lo seguiría cableando.
fn engram_wake(entorno: &Entorno) -> Option<String> {
    if let Some(v) = entorno.variable("ENGRAM_WAKE") {
        return Some(v.to_string());
    }
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    let re = Regex::constante(&R, "^\\s*ENGRAM_WAKE\\s*=\\s*(.*?)\\s*$", "im")?;
    let texto = crate::lectura_acotada::leer_texto_laxo(
        entorno.unir(&[&entorno.raiz, ".env"]),
        crate::config::TOPE_ENV,
    )
    .ok()?;
    let valor = re.buscar(&texto).ok()??.grupo(1)?.to_string();
    // `replace(/^["']|["']$/g, '')`: cada comilla de un extremo se quita por separado.
    let sin_inicio = valor.strip_prefix(['"', '\'']).unwrap_or(&valor);
    Some(
        sin_inicio
            .strip_suffix(['"', '\''])
            .unwrap_or(sin_inicio)
            .to_string(),
    )
}

/// ¿Se cablean los hooks del toque? Dos condiciones: `ENGRAM_WAKE` no está apagada y Claude Code
/// es `>= 2.1.332`. La versión es obligatoria porque `asyncRewake` solo está verificado desde esa
/// versión: en una anterior el oído podría ejecutarse en primer plano y bloquear el cierre de cada
/// turno. Sin versión detectada se presume insuficiente (se activa al reinstalar, no se arriesga).
pub fn decidir_toque(entorno: &Entorno) -> DecisionToque {
    if !interpretar_bool(engram_wake(entorno).as_deref(), true) {
        return DecisionToque {
            activo: false,
            motivo: Some(MotivoToque::Apagado),
            version: None,
        };
    }
    let Some(version) = detectar_version_claude(entorno, true) else {
        return DecisionToque {
            activo: false,
            motivo: Some(MotivoToque::VersionNoDetectada),
            version: None,
        };
    };
    if compara_version(&version, CLAUDE_CODE_MIN_TOQUE) == Ordering::Less {
        return DecisionToque {
            activo: false,
            motivo: Some(MotivoToque::VersionInsuficiente),
            version: Some(version),
        };
    }
    DecisionToque {
        activo: true,
        motivo: None,
        version: Some(version),
    }
}

/// Texto cara a usuario de una decisión del toque (plan y aplicación).
pub fn describir_toque(t: &DecisionToque) -> String {
    if t.activo {
        return "toque en el hombro activado".to_string();
    }
    match t.motivo {
        Some(MotivoToque::Apagado) => "toque en el hombro NO activado: ENGRAM_WAKE está apagada (si estaba cableado, se retira)".to_string(),
        Some(MotivoToque::VersionInsuficiente) => format!(
            "toque en el hombro NO activado: tu Claude Code es {} y el toque necesita {CLAUDE_CODE_MIN_TOQUE} o superior. Actualiza Claude Code y vuelve a ejecutar el instalador (si estaba cableado, se retira)",
            t.version.as_deref().unwrap_or("undefined")
        ),
        _ => "toque en el hombro NO activado: no se ha podido detectar la versión de Claude Code. Actualiza Claude Code y vuelve a ejecutar el instalador (si estaba cableado, se retira)".to_string(),
    }
}

/// Matcher de un evento DERIVADO de los reflejos del genoma con ese `event` (fuente única: mover
/// un reflejo en `recursos/adn.json` lo recoge el instalador solo, sin números escritos a mano que
/// deriven). Une sin repetidos los matchers de los reflejos del evento; los de `*` (todas las
/// herramientas) no aportan patrón. Vacío si no hay ninguno: el hook se registra sin matcher.
///
/// Se UNEN también las herramientas que necesitan los propios hooks ([`herramientas_del_hook`]: las que
/// vigilan las guardas y las consolas de la nota tras un commit): sin ellas en el matcher Claude Code ni lanzaría el hook
/// para un `Write` y el freno no actuaría jamás. Sin repetidos y en orden estable: primero los
/// patrones de los reflejos, en el orden del ADN, y después esas herramientas.
fn matcher_del_evento(adn: &Adn, evento: &str) -> Option<String> {
    let mut patrones: Vec<&str> = Vec::new();
    for s in &adn.reflejos {
        if s.event.as_deref() != Some(evento) {
            continue;
        }
        let Some(m) = s.matcher.as_deref().filter(|m| !m.is_empty() && *m != "*") else {
            continue;
        };
        if !patrones.contains(&m) {
            patrones.push(m);
        }
    }
    let fase = match evento {
        "PreToolUse" => Some(guardas::Fase::Antes),
        "PostToolUse" => Some(guardas::Fase::Despues),
        _ => None,
    };
    for herramienta in fase.map(herramientas_del_hook).unwrap_or_default() {
        if !patrones.contains(&herramienta) {
            patrones.push(herramienta);
        }
    }
    (!patrones.is_empty()).then(|| patrones.join("|"))
}

fn definicion(
    entorno: &Entorno,
    guion: &'static str,
    matcher: Option<String>,
    extra: Vec<(&'static str, Valor)>,
) -> DefinicionHook {
    DefinicionHook {
        guion,
        orden: orden_de_script(entorno.plataforma, &entorno.bin(), guion, false),
        timeout: timeout_de(guion),
        matcher,
        extra,
    }
}

/// Hooks de Engram a cablear en Claude Code, por evento y en el orden de cableado. `toque`
/// incluye los del toque en el hombro (el oído en `Stop` y el de límite en `StopFailure`); lo
/// decide [`decidir_toque`], aquí solo se materializa.
pub fn hooks_claude_code(
    entorno: &Entorno,
    adn: &Adn,
    toque: bool,
) -> Vec<(String, Vec<DefinicionHook>)> {
    let d = |g: &'static str| definicion(entorno, g, None, Vec::new());
    let mut stop = vec![d("hook-stop.js")];
    if toque {
        // SIN `asyncRewake` Claude Code ejecutaría el oído en primer plano y bloquearía el
        // cierre de cada turno hasta su timeout; con él corre en segundo plano y despierta al salir.
        stop.push(definicion(
            entorno,
            "hook-oido.js",
            None,
            vec![("asyncRewake", Valor::Booleano(true))],
        ));
    }
    let mut hooks: Vec<(String, Vec<DefinicionHook>)> = vec![
        // Arranque real: el ADN entra al abrir la ventana, antes del primer prompt.
        ("SessionStart".into(), vec![d("hook-session-start.js")]),
        ("UserPromptSubmit".into(), vec![d("hook-user-prompt.js")]),
        // Taps pre y post acción: matcher derivado de los reflejos MÁS las herramientas que vigilan
        // las guardas de las capas (el freno es lo único que puede denegar).
        (
            "PreToolUse".into(),
            vec![definicion(
                entorno,
                "hook-pretooluse.js",
                matcher_del_evento(adn, "PreToolUse"),
                Vec::new(),
            )],
        ),
        (
            "PostToolUse".into(),
            vec![definicion(
                entorno,
                "hook-posttooluse.js",
                matcher_del_evento(adn, "PostToolUse"),
                Vec::new(),
            )],
        ),
        (
            "PostToolUseFailure".into(),
            vec![d("hook-posttoolusefailure.js")],
        ),
        ("Stop".into(), stop),
    ];
    if toque {
        // Corte por límite de uso: solo el error `rate_limit` (el matcher evita ejecutarlo en el
        // resto de fallos de API). Síncrono y corto: solo anota la hora de reposición.
        hooks.push((
            "StopFailure".into(),
            vec![definicion(
                entorno,
                "hook-stopfailure.js",
                Some("rate_limit".into()),
                Vec::new(),
            )],
        ));
    }
    hooks.extend([
        ("SubagentStart".into(), vec![d("hook-subagent-start.js")]),
        // Cosecha al cierre del SUBAGENTE: su contexto muere con él.
        ("SubagentStop".into(), vec![d("hook-subagent-stop.js")]),
        // Cierre de sesión: telemetría observacional, no inyecta.
        ("SessionEnd".into(), vec![d("hook-session-end.js")]),
        // Pre-compactación: telemetría del canario e instrucciones al resumidor.
        ("PreCompact".into(), vec![d("hook-precompact.js")]),
        // Modelo REAL de la sesión: el único evento que lo trae siempre.
        ("PostModelSwitch".into(), vec![d("hook-postmodelswitch.js")]),
    ]);
    hooks
}

/// Hooks para VS Code (Agent hooks): solo se IMPRIMEN como instrucciones, nunca se escriben.
pub fn hooks_vscode(entorno: &Entorno) -> Vec<(String, Vec<DefinicionHook>)> {
    let d = || definicion(entorno, "hook-vscode.js", None, Vec::new());
    vec![
        ("SessionStart".into(), vec![d()]),
        ("UserPromptSubmit".into(), vec![d()]),
    ]
}

/// Descripción del plan: `registrar <Evento> (<orden> + <orden>), … en settings.json
/// (idempotente); <texto del toque>`. Cada hook se nombra por su orden de `engram`
/// ([`nombre_de_orden`]), no por el guion de Node que ya no existe.
pub fn descripcion_plan(hooks: &[(String, Vec<DefinicionHook>)], toque: &DecisionToque) -> String {
    let eventos = hooks
        .iter()
        .map(|(ev, defs)| {
            let ordenes: Vec<String> = defs.iter().map(|d| nombre_de_orden(d.guion)).collect();
            format!("{ev} ({})", ordenes.join(" + "))
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "registrar {eventos} en settings.json (idempotente); {}",
        describir_toque(toque)
    )
}

/// Ruta del `settings.json` según el ámbito.
pub fn ruta_settings(entorno: &Entorno, ambito: Ambito, workspace: &str) -> String {
    match ambito {
        Ambito::Global => entorno.unir(&[&entorno.home, ".claude", "settings.json"]),
        Ambito::Proyecto => entorno.unir(&[workspace, ".claude", "settings.json"]),
    }
}

/// ¿Están YA en los ajustes de usuario de Claude Code (`~/.claude/settings.json`) los hooks de ESTA
/// instalación? Lee el disco en el momento: es lo que decide si los hooks de la 4.x de un proyecto
/// se pueden quitar sin dejarlo sin ninguno. Un fichero ausente o ilegible es «no».
pub fn hooks_de_usuario_puestos(entorno: &Entorno) -> bool {
    hay_hooks_de_la_instalacion(&ruta_settings(entorno, Ambito::Global, ""), &entorno.bin())
}

/// ¿Hay en el `settings.json` de `ruta` algún hook de la instalación cuyo `bin/` es `bin`, en los
/// eventos que Engram gestiona? Dueño único de esa pregunta: el instalador ([`hooks_de_usuario_puestos`])
/// y la salud (lo que queda de la 4.x) la hacen igual. Ausente o ilegible: «no».
pub fn hay_hooks_de_la_instalacion(ruta: &str, bin: &str) -> bool {
    let Ok(Examen::Objeto(ajustes, _)) = examinar_json(ruta) else {
        return false;
    };
    let Some(Valor::Objeto(hooks)) = ajustes.obtener("hooks") else {
        return false;
    };
    let mut ordenes = Vec::new();
    for evento in EVENTOS_GESTIONADOS {
        if let Some(v) = hooks.obtener(evento) {
            recoger_ordenes(v, &mut ordenes);
        }
    }
    ordenes.iter().any(|o| es_orden_de_la_instalacion(o, bin))
}

/// Ruta del `settings.local.json` del workspace (los ajustes personales del proyecto). Único dueño
/// del nombre: el allowlist de permisos y la desinstalación lo comparten.
pub fn ruta_settings_local(entorno: &Entorno, workspace: &str) -> String {
    entorno.unir(&[workspace, ".claude", "settings.local.json"])
}

/// Los ficheros de ajustes de Claude Code donde pudo quedar algo nuestro, sin repetidos (con el
/// workspace en `~` el global y el del proyecto son el mismo fichero): el global, el del proyecto y
/// el local del proyecto. Una sola lista para que ninguna búsqueda de lo nuestro se deje uno.
pub fn rutas_de_ajustes(entorno: &Entorno, workspace: &str) -> Vec<String> {
    rutas_de_ajustes_en(entorno.plataforma, &entorno.home, workspace)
}

/// [`rutas_de_ajustes`] sin entorno (el inventario de rastros de Node trabaja con su alcance). El
/// primero es siempre el global.
pub fn rutas_de_ajustes_en(plataforma: Plataforma, home: &str, workspace: &str) -> Vec<String> {
    let mut vistas = std::collections::HashSet::new();
    [
        unir(plataforma, &[home, ".claude", "settings.json"]),
        unir(plataforma, &[workspace, ".claude", "settings.json"]),
        unir(plataforma, &[workspace, ".claude", "settings.local.json"]),
    ]
    .into_iter()
    .filter(|r| vistas.insert(norm_path(r)))
    .collect()
}

/// Planifica la acción de hooks de Claude Code.
pub fn planificar(
    ruta: String,
    ambito: Ambito,
    hooks: Vec<(String, Vec<DefinicionHook>)>,
    toque: DecisionToque,
) -> Accion {
    Accion {
        titulo: format!("Hooks Claude Code ({})", ambito.nombre()),
        descripcion: descripcion_plan(&hooks, &toque),
        efecto: Efecto::HooksClaude {
            ruta: ruta.clone(),
            hooks,
            toque,
        },
        ruta,
        tipo: Tipo::Fusionar,
    }
}

/// `String(h.command)` normalizado con `normPath`, como compara Node (un campo ausente es el texto
/// `undefined`).
fn comando_normalizado(h: &Valor) -> String {
    norm_path(
        &h.campo("command")
            .map_or_else(|| "undefined".to_string(), a_cadena_js),
    )
}

fn es_comando_propio(h: &Valor) -> bool {
    h.campo("command")
        .and_then(Valor::como_texto)
        .is_some_and(|c| reconocer_hook_propio(c).is_some())
}

fn hooks_del_grupo(g: &Valor) -> Option<&[Valor]> {
    g.campo("hooks").and_then(Valor::como_lista)
}

/// Reconcilia timeout, extras y matcher de UN grupo que ya apunta al hook deseado. Devuelve los
/// cambios hechos.
fn reconciliar_grupo(g: &mut Valor, def: &DefinicionHook, quiere: &str) -> u32 {
    let mut cambios = 0;
    let solo_engram = hooks_del_grupo(g).is_some_and(|hs| hs.iter().all(es_comando_propio));
    let timeout = Valor::Numero(f64::from(def.timeout));
    let Valor::Objeto(grupo) = g else {
        return 0;
    };
    // El timeout y los extras viven en NUESTRO hook; se reconcilian aunque el grupo sea mixto.
    if let Some(Valor::Lista(hooks)) = grupo.obtener_mut("hooks") {
        for h in hooks
            .iter_mut()
            .filter(|h| comando_normalizado(h) == quiere)
        {
            let Valor::Objeto(obj) = h else { continue };
            if obj.obtener("timeout") != Some(&timeout) {
                obj.insertar("timeout", timeout.clone());
                cambios += 1;
            }
            for (k, v) in &def.extra {
                if obj.obtener(k) != Some(v) {
                    obj.insertar(*k, v.clone());
                    cambios += 1;
                }
            }
        }
    }
    // El matcher solo se reconcilia en grupos 100 % Engram: no se toca el de un hook del usuario
    // que conviva en el mismo grupo.
    match (&def.matcher, solo_engram) {
        (Some(m), true) if grupo.obtener("matcher") != Some(&Valor::Texto(m.clone())) => {
            grupo.insertar("matcher", Valor::Texto(m.clone()));
            cambios += 1;
        }
        (None, true) if grupo.obtener("matcher").is_some() => {
            grupo.eliminar("matcher");
            cambios += 1;
        }
        _ => {}
    }
    cambios
}

/// Quita de cada grupo los hooks para los que `quitar` es cierto: un grupo que se queda sin hooks
/// desaparece y uno mixto conserva los del usuario. Lo comparten la fusión (retira los hooks
/// propios obsoletos) y la desinstalación (retira los de esta instalación): una sola regla de qué
/// es «quitar un hook de un grupo». Devuelve los grupos resultantes y los grupos mixtos tocados.
fn quitar_hooks(grupos: Vec<Valor>, quitar: &dyn Fn(&Valor) -> bool) -> (Vec<Valor>, u32) {
    let mut cambios = 0;
    let mut siguiente: Vec<Valor> = Vec::new();
    for mut g in grupos {
        let Some(hooks) = hooks_del_grupo(&g).filter(|hs| !hs.is_empty()) else {
            siguiente.push(g);
            continue;
        };
        if hooks.iter().all(quitar) {
            continue;
        }
        let restantes: Vec<Valor> = hooks.iter().filter(|h| !quitar(h)).cloned().collect();
        if restantes.len() != hooks.len() {
            if let Valor::Objeto(o) = &mut g {
                o.insertar("hooks", Valor::Lista(restantes));
            }
            cambios += 1;
        }
        siguiente.push(g);
    }
    (siguiente, cambios)
}

/// Fusiona los hooks deseados de UN evento sobre sus grupos actuales. Devuelve los grupos
/// resultantes y los cambios hechos.
fn fusionar_evento(grupos: Vec<Valor>, defs: &[DefinicionHook]) -> (Vec<Valor>, u32) {
    let originales = grupos.len();
    let quieren: Vec<String> = defs.iter().map(|d| norm_path(&d.orden)).collect();

    // (1) Retirar los hooks de Engram que ya no se desean: otra carpeta, la forma vieja frente a la
    // nueva, un hook apagado (el oído con ENGRAM_WAKE apagada).
    let obsoleto = |h: &Valor| es_comando_propio(h) && !quieren.contains(&comando_normalizado(h));
    let (mut siguiente, mut cambios) = quitar_hooks(grupos, &obsoleto);

    for def in defs {
        let quiere = norm_path(&def.orden);
        // (2) Colapsar duplicados del MISMO destino (conserva el primero) y reconciliar en sitio.
        let mut ya_esta = false;
        let mut conservados = Vec::with_capacity(siguiente.len());
        for mut g in siguiente {
            let apunta = hooks_del_grupo(&g)
                .is_some_and(|hs| hs.iter().any(|h| comando_normalizado(h) == quiere));
            if !apunta {
                conservados.push(g);
                continue;
            }
            if ya_esta {
                // Solo se quita NUESTRO hook repetido: el grupo puede llevar hooks del usuario y
                // descartarlo entero los borraba. Si no queda nada, el grupo desaparece.
                let (resto, tocados) = quitar_hooks(vec![g], &|h| comando_normalizado(h) == quiere);
                cambios += tocados;
                conservados.extend(resto);
                continue;
            }
            ya_esta = true;
            cambios += reconciliar_grupo(&mut g, def, &quiere);
            conservados.push(g);
        }
        siguiente = conservados;
        // (3) Si ningún grupo apunta ya al deseado, se añade.
        if !ya_esta {
            let mut grupo = Objeto::new();
            grupo.insertar("hooks", Valor::Lista(vec![def.valor_de_hook()]));
            if let Some(m) = &def.matcher {
                grupo.insertar("matcher", Valor::Texto(m.clone()));
            }
            siguiente.push(Valor::Objeto(grupo));
            cambios += 1;
        }
    }
    if siguiente.len() != originales {
        cambios += 1;
    }
    (siguiente, cambios)
}

/// Resultado de [`fusionar_hooks`]: cuántos cambios hizo y qué eventos tuvo que sustituir.
///
/// `fusionar_hooks` es el único dueño de la regla «qué eventos se sustituyen»; lo devuelve para que
/// quien escribe el fichero avise de ello sin recalcularla.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FusionHooks {
    /// Cambios hechos (0 = ya estaba todo bien).
    pub cambios: u32,
    /// Eventos cuyo valor no era una lista y se han sustituido por el de Engram.
    pub sustituidos: Vec<String>,
}

/// Fusiona los hooks deseados en `settings` (la raíz del `settings.json`, un objeto). Idempotente.
/// Devuelve los cambios hechos y los eventos sustituidos (ver [`FusionHooks`]).
///
/// # Errors
///
/// [`ErrorInstalador::Estructura`] si el campo `hooks` no es un objeto. Un evento cuyo valor no es
/// una lista NO es error: se sustituye y se devuelve en `sustituidos` para que se avise.
pub fn fusionar_hooks(
    ruta: &str,
    settings: &mut Objeto,
    deseados: &[(String, Vec<DefinicionHook>)],
) -> Result<FusionHooks, ErrorInstalador> {
    // `settings.hooks ??= {}`: un `hooks` nulo o ausente se crea; si es de otro tipo no se sabe
    // fusionar con seguridad.
    if settings.obtener("hooks").is_none_or(Valor::es_nulo) {
        settings.insertar("hooks", Valor::Objeto(Objeto::new()));
    }
    let Some(Valor::Objeto(hooks)) = settings.obtener_mut("hooks") else {
        return Err(ErrorInstalador::Estructura {
            ruta: ruta.to_string(),
            detalle: "el campo `hooks` no es un objeto".to_string(),
        });
    };
    // Eventos que Engram gestiona: los deseados ahora y los que desearía con el toque encendido
    // (así, con el toque apagado, se retiran sus hooks de `Stop` y `StopFailure`).
    let mut eventos: Vec<&str> = deseados.iter().map(|(e, _)| e.as_str()).collect();
    for e in EVENTOS_GESTIONADOS {
        if !eventos.contains(&e) {
            eventos.push(e);
        }
    }
    let mut fusion = FusionHooks::default();
    for evento in eventos {
        let defs: &[DefinicionHook] = deseados
            .iter()
            .find(|(e, _)| e == evento)
            .map_or(&[], |(_, d)| d.as_slice());
        // Causa raíz (M8-17): un valor que no es lista (`"SessionEnd": "texto"`) no se sabe fusionar.
        // Node lo pisaba en silencio; un error dejaría al usuario sin Engram por un campo ajeno
        // mal escrito. Se sustituye y se devuelve en `sustituidos` (el llamador avisa con la ruta
        // de la copia `.bak-*`, donde queda lo que había). Sin hooks deseados no se toca.
        let grupos = match hooks.obtener(evento) {
            Some(Valor::Lista(l)) => l.clone(),
            _ if defs.is_empty() => continue,
            Some(_) => {
                fusion.sustituidos.push(evento.to_string());
                Vec::new()
            }
            None => Vec::new(),
        };
        let (siguiente, n) = fusionar_evento(grupos, defs);
        fusion.cambios += n;
        if siguiente.is_empty() {
            // No dejar `Evento: []` tras limpiar.
            hooks.eliminar(evento);
        } else if let Some(v) = hooks.obtener_mut(evento) {
            *v = Valor::Lista(siguiente);
        } else {
            hooks.insertar(evento, Valor::Lista(siguiente));
        }
    }
    Ok(fusion)
}

/// Quita los hooks de ESTA instalación de un `settings.json` ya leído: inverso de
/// [`fusionar_hooks`]. Solo toca los eventos que Engram gestiona y, dentro de ellos, solo las
/// órdenes propias que apuntan a `bin_dir` ([`es_orden_de_la_instalacion`]): un hook de otra
/// herramienta, o de otra instalación de Engram, se queda donde está. Un evento que queda sin
/// grupos se quita (no se deja `Evento: []`) y `hooks` también si el vaciado fue obra nuestra.
/// No crea `hooks` si faltaba (la fusión sí lo hace: aquí un fichero sin hooks no cambia).
/// Devuelve cuántos eventos cambió.
///
/// # Errors
/// [`ErrorInstalador::Estructura`] si `hooks` existe y no es un objeto: no se sabe tocarlo.
pub fn retirar_hooks(
    ruta: &str,
    settings: &mut Objeto,
    bin_dir: &str,
) -> Result<u32, ErrorInstalador> {
    retirar_hooks_en(
        ruta,
        settings,
        &|c| es_orden_de_la_instalacion(c, bin_dir),
        Eventos::Gestionados,
    )
}

/// Como [`retirar_hooks`], pero para los hooks de la 4.x de `origen` ([`Origen::es_su_orden`]) y en
/// TODOS los eventos del fichero: la retirada de los hooks de la 4.x trasladada en un proyecto.
///
/// Causa raíz (11a): el inventario de rastros recoge las órdenes del origen de CUALQUIER evento
/// (una 4.x cableada a mano o editada por el usuario puede tenerlas en otro), y la retirada solo
/// miraba los gestionados: el pendiente quedaba «reparable» y repetir la orden no lo arreglaba
/// nunca. Recorrer todos es seguro aquí porque la marca es exacta (la raíz del origen), no el
/// patrón laxo `bin/hook-*.js` que obliga a la desinstalación a limitarse a los gestionados.
///
/// # Errors
/// [`ErrorInstalador::Estructura`] si `hooks` existe y no es un objeto: no se sabe tocarlo.
pub fn retirar_hooks_de_origen(
    ruta: &str,
    settings: &mut Objeto,
    origen: &Origen,
) -> Result<u32, ErrorInstalador> {
    retirar_hooks_en(ruta, settings, &|c| origen.es_su_orden(c), Eventos::Todos)
}

/// Qué eventos recorre una retirada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Eventos {
    /// Solo [`EVENTOS_GESTIONADOS`].
    Gestionados,
    /// Todos los del fichero.
    Todos,
}

/// Cuerpo común de [`retirar_hooks`] y [`retirar_hooks_de_origen`]: quita los hooks cuya orden
/// cumple `es_suya` en los eventos de `alcance`.
fn retirar_hooks_en(
    ruta: &str,
    settings: &mut Objeto,
    es_suya: &dyn Fn(&str) -> bool,
    alcance: Eventos,
) -> Result<u32, ErrorInstalador> {
    let propio = |h: &Valor| {
        h.campo("command")
            .and_then(Valor::como_texto)
            .is_some_and(es_suya)
    };
    let vacio = {
        let hooks = match settings.obtener_mut("hooks") {
            None | Some(Valor::Nulo) => return Ok(0),
            Some(Valor::Objeto(o)) => o,
            Some(_) => {
                return Err(ErrorInstalador::Estructura {
                    ruta: ruta.to_string(),
                    detalle: "el campo `hooks` no es un objeto".to_string(),
                })
            }
        };
        let mut cambios = 0;
        let eventos: Vec<String> = match alcance {
            Eventos::Gestionados => EVENTOS_GESTIONADOS.iter().map(|e| e.to_string()).collect(),
            Eventos::Todos => hooks.iter().map(|(e, _)| e.to_string()).collect(),
        };
        for evento in &eventos {
            let evento = evento.as_str();
            let Some(Valor::Lista(grupos)) = hooks.obtener(evento) else {
                continue;
            };
            let (despues, _) = quitar_hooks(grupos.clone(), &propio);
            if despues == *grupos {
                continue;
            }
            cambios += 1;
            if despues.is_empty() {
                hooks.eliminar(evento);
            } else if let Some(v) = hooks.obtener_mut(evento) {
                *v = Valor::Lista(despues);
            }
        }
        if cambios == 0 {
            return Ok(0);
        }
        (hooks.is_empty(), cambios)
    };
    if vacio.0 {
        settings.eliminar("hooks");
    }
    Ok(vacio.1)
}

/// Quita la `statusLine` si es la línea de estado de ESTA instalación: la pusimos nosotros (el
/// instalador solo la migra si ya lo es, así que que lleve nuestra orden es la marca) y dejarla
/// apuntando a un ejecutable borrado haría fallar cada refresco de Claude Code. Devuelve 1 si la
/// quitó.
pub fn retirar_status_line(settings: &mut Objeto, bin_dir: &str) -> u32 {
    let es_nuestra = settings
        .obtener("statusLine")
        .and_then(|l| l.campo("command"))
        .and_then(Valor::como_texto)
        .is_some_and(|c| {
            es_orden_de_la_instalacion(c, bin_dir)
                && reconocer_hook_propio(c).and_then(|h| h.guion).as_deref()
                    == Some(GUION_LINEA_ESTADO)
        });
    if es_nuestra {
        settings.eliminar("statusLine");
    }
    u32::from(es_nuestra)
}

/// Lo que la desinstalación quita de un `settings.json`: hooks y línea de estado. `true` si
/// cambió algo. Es la única definición, para el plan y para la aplicación.
fn retirar_de_ajustes(
    ruta: &str,
    settings: &mut Objeto,
    bin_dir: &str,
) -> Result<bool, ErrorInstalador> {
    Ok(retirar_hooks(ruta, settings, bin_dir)? + retirar_status_line(settings, bin_dir) > 0)
}

/// Planifica la retirada de los hooks y la línea de estado de un `settings.json`; `None` si no hay
/// nada nuestro.
pub fn planificar_retirada(entorno: &Entorno, ruta: &str) -> Option<Accion> {
    let bin = entorno.bin();
    Accion::de_retirada(
        "Hooks y línea de estado de Claude Code",
        ruta,
        "quitar los hooks de engram (engram hook …) y la línea de estado de esta instalación; los hooks y ajustes del usuario no se tocan (copia previa a .bak-<fecha>)",
        calcular_retirada(ruta, &bin, |o| retirar_de_ajustes(ruta, o, &bin)),
        Efecto::RetirarHooksClaude {
            ruta: ruta.to_string(),
        },
    )
}

/// Aplica la retirada: lee el `settings.json`, quita lo nuestro y lo reescribe con su formato.
///
/// # Errors
///
/// [`ErrorInstalador`] si el fichero existe y no es UTF-8, no es JSON válido o su raíz no es un
/// objeto (no se escribe nada), o si falla la escritura.
pub fn aplicar_retirada(cx: &mut Contexto, ruta: &str) -> Result<(), ErrorInstalador> {
    let bin = cx.entorno.bin();
    aplicar_retirada_json(cx, ruta, |o| retirar_de_ajustes(ruta, o, &bin))
}

/// Lleva la `statusLine` de Claude Code a la orden del ejecutable SOLO si ya es nuestra (forma
/// vieja `node …/bin/statusline-engram.js`, o nueva con otra raíz): una línea de estado es una
/// preferencia del usuario y el instalador no la crea. Devuelve 1 si la cambió.
pub fn migrar_status_line(entorno: &Entorno, settings: &mut Objeto) -> u32 {
    let Some(Valor::Objeto(linea)) = settings.obtener_mut("statusLine") else {
        return 0;
    };
    let Some(actual) = linea.obtener("command").and_then(Valor::como_texto) else {
        return 0;
    };
    let es_nuestra = reconocer_hook_propio(actual)
        .and_then(|h| h.guion)
        .as_deref()
        == Some(GUION_LINEA_ESTADO);
    if !es_nuestra {
        return 0;
    }
    let deseada = orden_de_script(
        entorno.plataforma,
        &entorno.bin(),
        GUION_LINEA_ESTADO,
        false,
    );
    if norm_path(actual) == norm_path(&deseada) {
        return 0;
    }
    linea.insertar("command", Valor::Texto(deseada));
    1
}

/// Aplica la acción: lee el `settings.json`, fusiona los hooks, migra la línea de estado y escribe
/// solo si algo cambió.
///
/// # Errors
///
/// [`ErrorInstalador`] si el fichero existe y no es UTF-8, no es JSON válido o su raíz no es un
/// objeto (no se escribe nada), o si falla la escritura. También [`ErrorInstalador::Estructura`] si
/// las secciones de hooks no tienen la forma esperada.
pub fn aplicar(
    cx: &mut Contexto,
    ruta: &str,
    hooks: &[(String, Vec<DefinicionHook>)],
    toque: &DecisionToque,
) -> Result<(), ErrorInstalador> {
    use super::consola::Nivel;
    if !toque.activo {
        let nivel = if toque.motivo == Some(MotivoToque::Apagado) {
            Nivel::Info
        } else {
            Nivel::Aviso
        };
        cx.consola.log(nivel, &describir_toque(toque));
    }
    let (mut settings, formato) = leer_objeto_json(cx, ruta)?;
    let fusion = fusionar_hooks(ruta, &mut settings, hooks)?;
    let anadidos = fusion.cambios + migrar_status_line(cx.entorno, &mut settings);
    if anadidos > 0 {
        let copia =
            escribir_json_con_formato_y_copia(cx.entorno, ruta, &Valor::Objeto(settings), formato)?;
        if !fusion.sustituidos.is_empty() {
            cx.consola.log(
                Nivel::Aviso,
                &aviso_eventos_sustituidos(ruta, &fusion.sustituidos, copia.as_deref()),
            );
        }
    }
    Ok(())
}

/// Texto del aviso por los eventos mal formados que se han sustituido (M8-17): una sola línea con
/// todos los nombres y, si hubo copia, dónde queda lo que había.
fn aviso_eventos_sustituidos(ruta: &str, eventos: &[String], copia: Option<&str>) -> String {
    let nombres = eventos
        .iter()
        .map(|e| format!("\u{ab}{e}\u{bb}"))
        .collect::<Vec<_>>();
    let (sujeto, verbo, destino) = if nombres.len() == 1 {
        ("el evento de hooks", "no tenía", "se ha sustituido por el")
    } else {
        (
            "los eventos de hooks",
            "no tenían",
            "se han sustituido por los",
        )
    };
    let mut texto = format!(
        "En {ruta}, {sujeto} {} {verbo} la forma que entiende Claude Code (debe ser una lista): {destino} de Engram.",
        nombres.join(", ")
    );
    if let Some(c) = copia {
        texto.push_str(&format!(" Lo que había queda guardado en {c}."));
    }
    texto
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::adn::{Clase, Spark};
    use crate::instalador::entorno::Reloj;
    use crate::json::{escribir, leer};
    use crate::tuberia::Plataforma;

    const CMD: &str = "node \"C:\\Users\\X\\Engram\\bin\\hook-session-start.js\"";

    fn def(orden: &str, timeout: u32, matcher: Option<&str>) -> DefinicionHook {
        DefinicionHook {
            guion: "hook-prueba.js",
            orden: orden.to_string(),
            timeout,
            matcher: matcher.map(str::to_string),
            extra: Vec::new(),
        }
    }

    /// Fusiona sobre un `settings` en JSON y devuelve (cambios, JSON compacto resultante).
    fn fusionar(json: &str, evento: &str, defs: Vec<DefinicionHook>) -> (u32, String) {
        let Ok(Valor::Objeto(mut o)) = leer(json) else {
            panic!("json de la prueba inválido");
        };
        let n = fusionar_hooks("ruta", &mut o, &[(evento.to_string(), defs)])
            .unwrap()
            .cambios;
        (n, escribir(&Valor::Objeto(o)).unwrap())
    }

    fn contar(json: &str, evento: &str) -> usize {
        leer(json)
            .unwrap()
            .campo("hooks")
            .and_then(|h| h.campo(evento))
            .and_then(Valor::como_lista)
            .map_or(0, <[Valor]>::len)
    }

    #[test]
    fn vector_6_instala_y_repite_sin_cambios() {
        let (n, j) = fusionar("{}", "SessionStart", vec![def(CMD, 30, None)]);
        assert!(n >= 1);
        assert_eq!(contar(&j, "SessionStart"), 1);
        assert!(j.contains("\"timeout\":30"));
        let (n2, j2) = fusionar(&j, "SessionStart", vec![def(CMD, 30, None)]);
        assert_eq!((n2, j2.as_str()), (0, j.as_str()));
    }

    #[test]
    fn vector_7_duplicados_por_mayusculas_y_separadores() {
        let (n, j) = fusionar(
            r#"{"hooks":{"SessionStart":[
              {"hooks":[{"type":"command","command":"node \"c:\\Users\\X\\Engram\\bin\\hook-session-start.js\""}]},
              {"hooks":[{"type":"command","command":"node \"C:/Users/X/Engram/bin/hook-session-start.js\""}]}]}}"#,
            "SessionStart",
            vec![def(CMD, 30, None)],
        );
        assert!(n >= 1);
        assert_eq!(contar(&j, "SessionStart"), 1);
    }

    #[test]
    fn un_grupo_duplicado_conserva_los_hooks_del_usuario() {
        let (_, j) = fusionar(
            r#"{"hooks":{"SessionStart":[
              {"hooks":[{"type":"command","command":"node \"C:/Users/X/Engram/bin/hook-session-start.js\""}]},
              {"hooks":[{"type":"command","command":"mi-script-del-usuario"},{"type":"command","command":"node \"c:\\Users\\X\\Engram\\bin\\hook-session-start.js\""}]}]}}"#,
            "SessionStart",
            vec![def(CMD, 30, None)],
        );
        assert!(j.contains("mi-script-del-usuario"), "{j}");
        assert_eq!(j.matches("hook-session-start.js").count(), 1, "{j}");
    }

    #[test]
    fn vectores_8_9_10_otra_carpeta_y_hooks_del_usuario() {
        // 8: un hook de Engram en otra carpeta se retira.
        let (_, j) = fusionar(
            r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"node \"C:\\Otra\\bin\\hook-session-start.js\""}]}]}}"#,
            "SessionStart",
            vec![def(CMD, 30, None)],
        );
        assert_eq!(contar(&j, "SessionStart"), 1);
        assert!(j.contains("Engram") && !j.contains("Otra"));
        // 9: uno del usuario se conserva.
        let usuario = r#"node \"C:\\mis-scripts\\notify.js\""#;
        let (_, j) = fusionar(
            &format!(
                r#"{{"hooks":{{"SessionStart":[{{"hooks":[{{"type":"command","command":"{usuario}"}}]}}]}}}}"#
            ),
            "SessionStart",
            vec![def(CMD, 30, None)],
        );
        assert_eq!(contar(&j, "SessionStart"), 2);
        assert!(j.contains("notify.js"));
        // 10: grupo mixto [usuario, Engram viejo en otra carpeta].
        let (_, j) = fusionar(
            &format!(
                r#"{{"hooks":{{"SessionStart":[{{"hooks":[{{"type":"command","command":"{usuario}"}},{{"type":"command","command":"node \"C:\\Otra\\bin\\hook-session-start.js\""}}]}}]}}}}"#
            ),
            "SessionStart",
            vec![def(CMD, 30, None)],
        );
        assert_eq!(contar(&j, "SessionStart"), 2);
        assert!(j.contains("notify.js") && !j.contains("Otra"));
    }

    #[test]
    fn vector_11_matcher_y_timeout_se_reconcilian_en_sitio() {
        let pre = "node \"C:\\E\\bin\\hook-pretooluse.js\"";
        let (n, j) = fusionar(
            "{}",
            "PreToolUse",
            vec![def(pre, 5, Some("Write|Edit|Bash"))],
        );
        assert!(n >= 1 && j.contains("\"matcher\":\"Write|Edit|Bash\""));
        assert_eq!(
            fusionar(&j, "PreToolUse", vec![def(pre, 5, Some("Write|Edit|Bash"))]).0,
            0
        );
        let (n, j2) = fusionar(&j, "PreToolUse", vec![def(pre, 99, Some("Read|Grep|Glob"))]);
        assert!(n >= 1);
        assert_eq!(contar(&j2, "PreToolUse"), 1);
        assert!(j2.contains("\"matcher\":\"Read|Grep|Glob\"") && j2.contains("\"timeout\":99"));
        assert_eq!(
            fusionar(
                &j2,
                "PreToolUse",
                vec![def(pre, 99, Some("Read|Grep|Glob"))]
            )
            .0,
            0
        );
    }

    #[test]
    fn vectores_13_14_toque_apagado_retira_lo_nuestro_y_respeta_lo_ajeno() {
        let stop = "\"C:\\E\\bin\\engram.exe\" hook stop";
        let oido = "\"C:\\E\\bin\\engram.exe\" hook oido";
        let fallo = "\"C:\\E\\bin\\engram.exe\" hook stopfailure";
        let ajeno =
            r#"{"type":"command","command":"node \"/opt/otra/bin/hook-otro.js\"","timeout":7}"#;
        let previo = format!(
            r#"{{"hooks":{{"Notification":[{{"hooks":[{ajeno}]}}],
              "Stop":[{{"hooks":[{{"type":"command","command":"node /mis/notify.js","timeout":7}}]}},
                      {{"hooks":[{{"type":"command","command":{stop:?},"timeout":10}}]}},
                      {{"hooks":[{{"type":"command","command":{oido:?},"timeout":10}}]}}],
              "StopFailure":[{{"matcher":"rate_limit","hooks":[{{"type":"command","command":"otra-herramienta","timeout":7}}]}},
                             {{"matcher":"otro","hooks":[{{"type":"command","command":{fallo:?},"timeout":99}}]}}]}}}}"#
        );
        // Toque apagado: Stop solo con hook-stop, el oído sale y StopFailure queda con lo ajeno.
        let mut o = match leer(&previo).unwrap() {
            Valor::Objeto(o) => o,
            _ => panic!(),
        };
        let deseados = vec![("Stop".to_string(), vec![def(stop, 10, None)])];
        assert!(fusionar_hooks("r", &mut o, &deseados).unwrap().cambios > 0);
        let j = escribir(&Valor::Objeto(o.clone())).unwrap();
        assert_eq!(contar(&j, "Stop"), 2, "notify.js del usuario y hook stop");
        assert_eq!(contar(&j, "StopFailure"), 1, "solo el ajeno");
        assert!(!j.contains("oido") && !j.contains("stopfailure"));
        assert!(
            j.contains("hook-otro.js"),
            "el evento no gestionado queda intacto"
        );
        // Segunda pasada: nada.
        assert_eq!(fusionar_hooks("r", &mut o, &deseados).unwrap().cambios, 0);
    }

    #[test]
    fn el_evento_vaciado_no_deja_una_lista_vacia() {
        let stop = "\"C:\\E\\bin\\engram.exe\" hook stopfailure";
        let (_, j) = fusionar(
            &format!(
                r#"{{"hooks":{{"StopFailure":[{{"matcher":"rate_limit","hooks":[{{"type":"command","command":{stop:?}}}]}}]}}}}"#
            ),
            "Stop",
            vec![def("\"C:\\E\\bin\\engram.exe\" hook stop", 10, None)],
        );
        assert!(!j.contains("StopFailure"), "{j}");
    }

    #[test]
    fn hooks_no_objeto_detiene_la_accion() {
        let Ok(Valor::Objeto(mut o)) = leer(r#"{"hooks":"x"}"#) else {
            panic!()
        };
        let r = fusionar_hooks("ruta", &mut o, &[("Stop".into(), vec![def("x", 1, None)])]);
        assert!(matches!(r, Err(ErrorInstalador::Estructura { .. })));
        assert_eq!(
            o.obtener("hooks"),
            Some(&Valor::Texto("x".into())),
            "intacto"
        );
    }

    /// M8-17: un evento que no es lista se sustituye, se devuelve en `sustituidos` y `aplicar`
    /// avisa con el evento y la copia `.bak-*` donde queda el valor original.
    #[test]
    fn un_evento_que_no_es_lista_se_sustituye_avisando_con_la_copia() {
        use crate::instalador::consola::Consola;
        let base = std::env::temp_dir().join(format!("engram-hooks-m817-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let ruta = base.join("settings.json").to_string_lossy().into_owned();
        let original = r#"{"hooks":{"SessionEnd":"no-es-lista"}}"#;
        std::fs::write(&ruta, original).unwrap();
        let hooks = vec![("SessionEnd".to_string(), vec![def("x", 1, None)])];

        let Ok(Valor::Objeto(mut o)) = leer(original) else {
            panic!()
        };
        let fusion = fusionar_hooks(&ruta, &mut o, &hooks).unwrap();
        assert_eq!(fusion.sustituidos, vec!["SessionEnd".to_string()]);

        let mut e = entorno_de_prueba();
        e.reloj = Reloj::escalonado(1_700_000_000_000, 1000);
        let (mut consola, memoria) = Consola::en_memoria();
        let toque = DecisionToque {
            activo: true,
            motivo: None,
            version: None,
        };
        let mut cx = Contexto {
            entorno: &e,
            consola: &mut consola,
        };
        aplicar(&mut cx, &ruta, &hooks, &toque).unwrap();

        let copias: Vec<String> = std::fs::read_dir(&base)
            .unwrap()
            .map(|d| d.unwrap().path().to_string_lossy().into_owned())
            .filter(|p| p.contains(".bak-"))
            .collect();
        assert_eq!(copias.len(), 1, "{copias:?}");
        assert_eq!(std::fs::read_to_string(&copias[0]).unwrap(), original);
        let salida = memoria.texto();
        assert!(salida.contains("\u{ab}SessionEnd\u{bb}"), "{salida}");
        assert!(
            salida.contains(&format!("Lo que había queda guardado en {}.", copias[0])),
            "{salida}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn statusline_vector_17() {
        let e = entorno_de_prueba();
        let nueva = orden_de_script(e.plataforma, &e.bin(), GUION_LINEA_ESTADO, false);
        let Ok(Valor::Objeto(mut o)) = leer(
            r#"{"statusLine":{"type":"command","command":"node \"/r/bin/statusline-engram.js\""}}"#,
        ) else {
            panic!()
        };
        assert_eq!(migrar_status_line(&e, &mut o), 1);
        assert!(escribir(&Valor::Objeto(o.clone()))
            .unwrap()
            .contains("statusline"));
        assert_eq!(
            o.obtener("statusLine")
                .and_then(|s| s.campo("command"))
                .and_then(Valor::como_texto),
            Some(nueva.as_str())
        );
        assert_eq!(migrar_status_line(&e, &mut o), 0);
        let Ok(Valor::Objeto(mut ajena)) =
            leer(r#"{"statusLine":{"command":"node \"C:\\mi\\linea.js\""}}"#)
        else {
            panic!()
        };
        assert_eq!(migrar_status_line(&e, &mut ajena), 0);
        let Ok(Valor::Objeto(mut sin)) = leer("{}") else {
            panic!()
        };
        assert_eq!(migrar_status_line(&e, &mut sin), 0);
        assert!(sin.obtener("statusLine").is_none(), "no se crea");
    }

    fn entorno_de_prueba() -> Entorno {
        Entorno {
            plataforma: Plataforma::Windows,
            home: "C:\\h".into(),
            cwd: "C:\\w".into(),
            cwd_origen: "C:\\w".into(),
            raiz: "C:\\Engram".into(),
            variables: Default::default(),
            reloj: Reloj::Sistema,
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: crate::instalador::extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "1".into(),
        }
    }

    fn adn_de_prueba() -> Adn {
        let reflejo = |id: &str, evento: Option<&str>, matcher: Option<&str>| Spark {
            id: id.into(),
            trigger: "t".into(),
            lesson: "l".into(),
            clase: Clase::Reflejo,
            event: evento.map(str::to_string),
            matcher: matcher.map(str::to_string),
            tap: None,
        };
        Adn {
            version: "t".into(),
            referencia: vec![],
            reflejos: vec![
                reflejo("a", Some("PreToolUse"), Some("Read|Grep")),
                reflejo(
                    "b",
                    Some("PreToolUse"),
                    Some("mcp__engram__(correct|forget)"),
                ),
                reflejo("c", Some("PostToolUse"), Some("Read")),
                reflejo("d", Some("PostToolUse"), Some("Read")),
                reflejo("e", Some("PostToolUseFailure"), Some("*")),
                reflejo("f", None, Some("Solo")),
                reflejo("g", Some("Stop"), Some("")),
            ],
        }
    }

    #[test]
    fn matchers_derivados_de_los_reflejos() {
        let adn = adn_de_prueba();
        // Los patrones de los reflejos van primero y detrás las herramientas de las guardas de las
        // capas (freno de escritura y guarda de turno antes; carga de capa después) y las consolas.
        assert_eq!(
            matcher_del_evento(&adn, "PreToolUse").as_deref(),
            Some("Read|Grep|mcp__engram__(correct|forget)|Write|Edit|MultiEdit|NotebookEdit|mcp__engram__set_preference")
        );
        assert_eq!(
            matcher_del_evento(&adn, "PostToolUse").as_deref(),
            Some("Read|mcp__engram__get_preferences|Bash|PowerShell"),
            "sin repetidos"
        );
        assert_eq!(
            matcher_del_evento(&adn, "PostToolUseFailure"),
            None,
            "`*` no aporta patrón"
        );
        assert_eq!(matcher_del_evento(&adn, "Stop"), None, "matcher vacío");
        assert_eq!(matcher_del_evento(&adn, "Otro"), None);
    }

    #[test]
    fn una_herramienta_de_las_guardas_que_ya_pide_un_reflejo_no_se_repite() {
        let mut adn = adn_de_prueba();
        adn.reflejos.push(Spark {
            id: "w".into(),
            trigger: "t".into(),
            lesson: "l".into(),
            clase: Clase::Reflejo,
            event: Some("PreToolUse".into()),
            matcher: Some("Write".into()),
            tap: None,
        });
        let m = matcher_del_evento(&adn, "PreToolUse").unwrap();
        assert_eq!(m.matches("Write").count(), 1, "{m}");
        assert!(
            m.contains("Edit") && m.contains("mcp__engram__set_preference"),
            "{m}"
        );
    }

    /// Criterio 22 (parte del instalador): actualizar desde la 5.0.0 deja el freno cableado sin
    /// pasos manuales. La 5.0.0 cableaba `PreToolUse` solo con el matcher de los reflejos; la
    /// reconciliación debe reescribirlo con el nuevo, que cubre las herramientas de las guardas.
    #[test]
    fn un_matcher_de_la_5_0_0_se_reconcilia_con_el_de_las_guardas() {
        let adn = adn_de_prueba();
        let pre = "node \"C:\\E\\bin\\hook-pretooluse.js\"";
        let antiguo = "Read|Grep|mcp__engram__(correct|forget)";
        let (_, instalado) = fusionar("{}", "PreToolUse", vec![def(pre, 5, Some(antiguo))]);
        let nuevo = matcher_del_evento(&adn, "PreToolUse");
        let (n, j) = fusionar(
            &instalado,
            "PreToolUse",
            vec![def(pre, 5, nuevo.as_deref())],
        );
        assert!(n >= 1, "la reconciliación debe cambiar algo");
        assert_eq!(contar(&j, "PreToolUse"), 1);
        assert!(
            j.contains("|Write|Edit|MultiEdit|NotebookEdit|mcp__engram__set_preference\""),
            "{j}"
        );
        assert!(!j.contains(&format!("\"matcher\":\"{antiguo}\"")), "{j}");
        // Una segunda pasada ya no cambia nada.
        assert_eq!(
            fusionar(&j, "PreToolUse", vec![def(pre, 5, nuevo.as_deref())]).0,
            0
        );
    }

    #[test]
    fn el_filtro_de_despues_de_la_5_1_0_se_pone_al_dia_con_las_consolas() {
        let adn = adn_de_prueba();
        let post = "\"C:\\E\\bin\\engram.exe\" hook posttooluse";
        let antiguo = "Read|mcp__engram__get_preferences";
        let (_, instalado) = fusionar("{}", "PostToolUse", vec![def(post, 5, Some(antiguo))]);
        let nuevo = matcher_del_evento(&adn, "PostToolUse").unwrap();
        assert!(nuevo.ends_with("|Bash|PowerShell"), "{nuevo}");
        let poner = |j: &str| fusionar(j, "PostToolUse", vec![def(post, 5, Some(&nuevo))]);
        let (n, j) = poner(&instalado);
        assert!(n >= 1, "la reconciliación debe cambiar algo");
        assert_eq!(contar(&j, "PostToolUse"), 1);
        assert!(j.contains(&format!("\"matcher\":\"{nuevo}\"")), "{j}");
        assert_eq!(poner(&j).0, 0, "una segunda pasada no cambia nada");
    }

    #[test]
    fn los_eventos_gestionados_son_los_del_cableado_con_toque() {
        // Guarda de DRY: la lista de eventos gestionados y la de `hooks_claude_code` no deben
        // divergir (una sin la otra dejaría hooks sin retirar o sin cablear).
        let e = entorno_de_prueba();
        let con_toque = hooks_claude_code(&e, &adn_de_prueba(), true);
        let nombres: Vec<&str> = con_toque.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(nombres, EVENTOS_GESTIONADOS);
        let sin_toque = hooks_claude_code(&e, &adn_de_prueba(), false);
        assert_eq!(sin_toque.len(), 11);
        assert_eq!(
            con_toque.iter().map(|(_, d)| d.len()).sum::<usize>(),
            13,
            "13 hooks con toque (spec 2.1)"
        );
        assert_eq!(sin_toque.iter().map(|(_, d)| d.len()).sum::<usize>(), 11);
        // Ningún hook cableado compone ya `node <guion>`: todos salen de la tabla de órdenes. Con
        // los de VS Code (que solo se imprimen) cubre cada guion que este módulo emite.
        let en_node: Vec<&str> = con_toque
            .iter()
            .flat_map(|(_, d)| d)
            .chain(hooks_vscode(&e).iter().flat_map(|(_, d)| d))
            .filter(|d| d.orden.starts_with("node "))
            .map(|d| d.guion)
            .collect();
        assert!(en_node.is_empty(), "guiones sin orden de Rust: {en_node:?}");
    }

    /// Reinstalar sobre la forma Node de `SessionStart` (el hook con base de datos de Claude Code)
    /// deja UNA sola entrada, la del ejecutable, y una segunda pasada no cambia nada. Sin esto, un
    /// usuario que actualiza arrastraría dos arranques (el viejo y el nuevo) en cada sesión.
    #[test]
    fn reinstalar_sobre_la_forma_node_del_arranque_deja_una_entrada_de_rust() {
        let e = entorno_de_prueba();
        let hooks = hooks_claude_code(&e, &adn_de_prueba(), false);
        let rust = orden_de_script(e.plataforma, &e.bin(), "hook-session-start.js", false);
        for vieja in [
            "node \"C:\\Otra\\bin\\hook-session-start.js\"",
            "node \"C:\\Engram\\bin\\hook-session-start.js\"",
        ] {
            let json = format!(
                r#"{{"hooks":{{"SessionStart":[{{"hooks":[{{"type":"command","command":{}}}]}}]}}}}"#,
                escribir(&Valor::Texto(vieja.to_string())).unwrap()
            );
            let Ok(Valor::Objeto(mut o)) = leer(&json) else {
                panic!("json de la prueba inválido")
            };
            assert!(
                fusionar_hooks("ruta", &mut o, &hooks).unwrap().cambios > 0,
                "{vieja}"
            );
            let texto = escribir(&Valor::Objeto(o.clone())).unwrap();
            assert_eq!(texto.matches("session-start").count(), 1, "{texto}");
            assert!(!texto.contains("hook-session-start.js"), "{texto}");
            assert!(texto.contains(&escribir(&Valor::Texto(rust.clone())).unwrap()));
            assert_eq!(
                fusionar_hooks("ruta", &mut o, &hooks).unwrap().cambios,
                0,
                "idempotente"
            );
        }
    }

    #[test]
    fn la_descripcion_del_plan_nombra_ordenes_de_engram_y_no_guiones_de_node() {
        let e = entorno_de_prueba();
        let toque = DecisionToque {
            activo: true,
            motivo: None,
            version: None,
        };
        let d = descripcion_plan(&hooks_claude_code(&e, &adn_de_prueba(), false), &toque);
        assert!(
            d.contains("SessionStart (engram hook session-start)"),
            "{d}"
        );
        // «settings.json» contiene «.js»: se busca el prefijo de los guiones de Node.
        assert!(!d.contains("hook-"), "{d}");
    }

    #[test]
    fn descripcion_del_toque() {
        assert_eq!(
            describir_toque(&DecisionToque {
                activo: true,
                motivo: None,
                version: None
            }),
            "toque en el hombro activado"
        );
        let t = DecisionToque {
            activo: false,
            motivo: Some(MotivoToque::VersionInsuficiente),
            version: Some("2.1.331".into()),
        };
        assert!(describir_toque(&t)
            .contains("tu Claude Code es 2.1.331 y el toque necesita 2.1.332 o superior"));
    }
}

#[cfg(test)]
mod pruebas_retirada {
    use super::*;
    use crate::json::leer;

    const BIN: &str = "/r/bin";

    fn objeto(json: &str) -> Objeto {
        match leer(json).unwrap() {
            Valor::Objeto(o) => o,
            otro => panic!("no es un objeto: {otro:?}"),
        }
    }

    /// Solo se quitan los hooks de ESTA instalación: el de otra carpeta, los de otras herramientas y
    /// los eventos que Engram no gestiona se quedan; un grupo mixto conserva el hook del usuario.
    #[test]
    fn solo_se_quitan_los_hooks_de_esta_instalacion() {
        let mut s = objeto(
            r#"{"hooks":{
              "Stop":[
                {"hooks":[{"type":"command","command":"\"/r/bin/engram\" hook stop"},{"type":"command","command":"mio.sh"}]},
                {"hooks":[{"type":"command","command":"\"/otra/bin/engram\" hook stop"}]},
                {"hooks":[{"type":"command","command":"\"/r/bin/engram\" hook oido"}]}],
              "Notification":[{"hooks":[{"type":"command","command":"\"/r/bin/engram\" hook stop"}]}]},
              "statusLine":{"type":"command","command":"\"/otra/bin/engram\" statusline"}}"#,
        );
        assert_eq!(retirar_hooks("x", &mut s, BIN).unwrap(), 1);
        assert_eq!(
            retirar_status_line(&mut s, BIN),
            0,
            "la línea de otra instalación se queda"
        );
        let esperado = objeto(
            r#"{"hooks":{
              "Stop":[
                {"hooks":[{"type":"command","command":"mio.sh"}]},
                {"hooks":[{"type":"command","command":"\"/otra/bin/engram\" hook stop"}]}],
              "Notification":[{"hooks":[{"type":"command","command":"\"/r/bin/engram\" hook stop"}]}]},
              "statusLine":{"type":"command","command":"\"/otra/bin/engram\" statusline"}}"#,
        );
        assert_eq!(s, esperado);
    }

    /// Sin `hooks` el fichero no cambia (la fusión crea `hooks: {}`; la retirada no), y si lo único
    /// que había era lo nuestro `hooks` desaparece entero.
    #[test]
    fn no_crea_hooks_y_los_vacia_del_todo_si_eran_solo_nuestros() {
        let mut sin = objeto(r#"{"model":"opus"}"#);
        assert_eq!(retirar_hooks("x", &mut sin, BIN).unwrap(), 0);
        assert_eq!(sin, objeto(r#"{"model":"opus"}"#));
        let mut solo = objeto(
            r#"{"model":"opus","hooks":{"Stop":[{"hooks":[{"type":"command","command":"\"/r/bin/engram\" hook stop"}]}]},
               "statusLine":{"type":"command","command":"\"/r/bin/engram\" statusline"}}"#,
        );
        assert_eq!(retirar_hooks("x", &mut solo, BIN).unwrap(), 1);
        assert_eq!(retirar_status_line(&mut solo, BIN), 1);
        assert_eq!(solo, objeto(r#"{"model":"opus"}"#));
        // Un `hooks` que no es un objeto no se sabe tocar.
        let mut raro = objeto(r#"{"hooks":[1]}"#);
        assert!(matches!(
            retirar_hooks("x", &mut raro, BIN),
            Err(ErrorInstalador::Estructura { .. })
        ));
    }

    /// Una carpeta con el mismo prefijo no es la nuestra (`/r/bin` frente a `/r/bin2`).
    #[test]
    fn la_carpeta_se_compara_entera() {
        let mut s = objeto(
            r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"\"/r/bin2/engram\" hook stop"}]}]}}"#,
        );
        assert_eq!(retirar_hooks("x", &mut s, BIN).unwrap(), 0);
    }
}
