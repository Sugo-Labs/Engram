//! Comprobaciones de la integración con los CLIENTES: hooks de Claude Code, toque en el hombro,
//! hooks de Antigravity, órdenes aún en forma vieja y el ejecutable al que apuntan las nuevas.
//!
//! El orden de las comprobaciones y de los recuentos es el de Node: decide el del informe y el de
//! la lista de órdenes pendientes de migrar.
//!
//! Puerta pública (del módulo padre): `clientes`.

use super::cableado::{
    bloque_antigravity, entrada_mcp, herramientas_sin_cubrir, linea_de_estado, HooksClaude,
    Propias, EVENTOS_CLAUDE,
};
use super::informe::{Estado, Informe, Remedio};
use super::mundo::Mundo;
use crate::actualizador::Version;
use crate::compat_js::a_minusculas;
use crate::config::interpretar_bool;
use crate::hooks::guardas::Fase;
use crate::hooks::transcript::{compara_version, CLAUDE_CODE_MIN_TOQUE};
use crate::instalador::extension_editor;
use crate::instalador::hooks_antigravity::{estado_de, EstadoHook, HOOKS_ANTIGRAVITY};
use crate::instalador::mcp_antigravity::RUTA_BAJO_HOME;
use crate::instalador::ordenes_propias::{
    es_orden_pendiente, reconocer_hook_propio, reconocer_servidor_mcp, Forma, GUION_LINEA_ESTADO,
};
use crate::instalador::version_claude::version_claude_en_disco;
use std::cmp::Ordering;
use std::path::Path;

/// Cómo se informa un hook de Claude Code.
struct HookClaude {
    id: &'static str,
    etiqueta: &'static str,
    evento: &'static str,
    /// Gravedad si falta: los del núcleo (recall y cierre) son fallo; el resto, mejoras.
    si_falta: Estado,
    cableado: &'static str,
    sin_cablear: &'static str,
    /// ¿Lleva el remedio del instalador si falta? (Node no se lo puso a los de telemetría.)
    remedio: bool,
}

/// Los hooks de Claude Code, en el orden del informe.
const HOOKS_CLAUDE: [HookClaude; 11] = [
    HookClaude {
        id: "hook_recall",
        etiqueta: "Hook de turno (UserPromptSubmit)",
        evento: "UserPromptSubmit",
        si_falta: Estado::Fallo,
        cableado: "cableado → da la hora en cada turno y, cuando toca, los hábitos del ADN, las pendientes vencidas y el bloque de arranque que la sesión aún no tenga; el corpus es PULL on-demand vía recall()",
        sin_cablear: "NO cableado → el agente no recibe la hora, los hábitos del ADN ni las pendientes vencidas, y sin SessionStart tampoco el bloque de arranque (el corpus sigue accesible PULL vía recall())",
        remedio: true,
    },
    HookClaude {
        id: "hook_stop",
        etiqueta: "Hook de cierre / termómetro (Stop)",
        evento: "Stop",
        si_falta: Estado::Fallo,
        cableado: "cableado → al cerrar turno te recuerda marcar útiles (mark_useful) y capturar (remember)",
        sin_cablear: "NO cableado → mark_useful/remember al cerrar NO se disparan: el feedback (importance) se estanca",
        remedio: true,
    },
    HookClaude {
        id: "hook_subagent",
        etiqueta: "Hook subagente (SubagentStart)",
        evento: "SubagentStart",
        si_falta: Estado::Aviso,
        cableado: "cableado",
        sin_cablear: "no cableado (opcional)",
        remedio: true,
    },
    HookClaude {
        id: "hook_subagent_stop",
        etiqueta: "Hook de cierre de subagente (SubagentStop)",
        evento: "SubagentStop",
        si_falta: Estado::Aviso,
        cableado: "cableado → al cerrar un subagente libera sus marcas de capas de preferencias y anota el cierre en el canary (no inyecta nada)",
        sin_cablear: "no cableado → las marcas de capas de un subagente no se liberan al cerrar y sus cierres no quedan anotados",
        remedio: true,
    },
    HookClaude {
        id: "hook_session_start",
        etiqueta: "Hook de arranque (SessionStart)",
        evento: "SessionStart",
        si_falta: Estado::Aviso,
        cableado: "cableado → al abrir la sesión carga los reflejos del ADN, el handoff y los avisos, y dice cómo llegar a las preferencias (BOOT)",
        sin_cablear: "no cableado → los reflejos del ADN y el resto del arranque entran en el 1er mensaje (colapsa con FIRST_MSG): funcional, pero sin arranque real",
        remedio: true,
    },
    HookClaude {
        id: "hook_pretooluse",
        etiqueta: "Hook recall pre-investigación · M7 (PreToolUse)",
        evento: "PreToolUse",
        si_falta: Estado::Aviso,
        cableado: "cableado → re-dispara el recall antes de investigar (adn-022: Read/Grep/Glob/Web) y el triage ¿vivió? antes de corregir/retirar memorias (adn-035); advisory, 1×/sesión",
        sin_cablear: "no cableado → el recall pre-investigación no se mecaniza (queda al hábito del agente)",
        remedio: true,
    },
    HookClaude {
        id: "hook_posttooluse",
        etiqueta: "Hook captura en caliente (PostToolUse)",
        evento: "PostToolUse",
        si_falta: Estado::Aviso,
        cableado: "cableado → tras Read/WebFetch/Grep/Glob recuerda capturar lo hallado en caliente (adn-030/032)",
        sin_cablear: "no cableado → la captura en caliente no se recuerda automáticamente",
        remedio: false,
    },
    HookClaude {
        id: "hook_posttoolusefailure",
        etiqueta: "Hook recall del error (PostToolUseFailure)",
        evento: "PostToolUseFailure",
        si_falta: Estado::Aviso,
        cableado: "cableado → ante un fallo de tool sugiere recall del error antes de reintentar (#449)",
        sin_cablear: "no cableado → no se recuerda consultar fallos previos antes de reintentar a ciegas",
        remedio: false,
    },
    HookClaude {
        id: "hook_session_end",
        etiqueta: "Hook de cierre de sesión (SessionEnd)",
        evento: "SessionEnd",
        si_falta: Estado::Aviso,
        cableado: "cableado → al cerrar la sesión despide su oído (cero-LLM, best-effort)",
        sin_cablear: "no cableado → el oído de una sesión cerrada no se despide al momento (sale por su vigilancia de ancestros)",
        remedio: false,
    },
    HookClaude {
        id: "hook_precompact",
        etiqueta: "Hook de pre-compactación (PreCompact)",
        evento: "PreCompact",
        si_falta: Estado::Aviso,
        cableado: "cableado → anota cada compactación en el canary (sesión y si fue manual o automática) e instruye al resumidor (best-effort)",
        sin_cablear: "no cableado → las compactaciones no se anotan y el resumidor no recibe instrucciones",
        remedio: false,
    },
    HookClaude {
        id: "hook_model_switch",
        etiqueta: "Hook de cambio de modelo (PostModelSwitch)",
        evento: "PostModelSwitch",
        si_falta: Estado::Aviso,
        cableado: "cableado → al cambiar de modelo lo anota en la sesión y en el canary",
        sin_cablear: "no cableado → los cambios de modelo no se anotan: de cada sesión solo consta, si el cliente lo manda, el modelo con el que arrancó",
        remedio: false,
    },
];

/// Textos de un hook de Antigravity: `(id, etiqueta, cableado, sin cablear)`. La LISTA de eventos
/// es la del instalador (`HOOKS_ANTIGRAVITY`); aquí solo vive el texto, y un evento nuevo sin
/// texto se audita igual con una etiqueta genérica en vez de quedarse fuera (como `SessionStart`
/// y `PostToolUse` en Node hasta 4.19).
fn textos_antigravity(evento: &str) -> (String, String, String, String) {
    // La orden del remedio sale de su dueño (`Remedio::hooks`), el mismo que el botón del panel.
    let reejecuta = format!("reejecuta: {}", Remedio::hooks().orden_manual());
    let t = |id: &str, etiqueta: &str, ok: &str, ko: &str| {
        (
            id.to_string(),
            etiqueta.to_string(),
            ok.to_string(),
            format!("{ko}; {reejecuta}"),
        )
    };
    match evento {
        "SessionStart" => t(
            "hook_antigravity_session",
            "Hook Antigravity SessionStart (arranque persistente)",
            "cableado → preferencias, avisos, pendientes y handoff como mensaje de sistema que persiste en la conversación, una sola vez por conversación",
            "no cableado → el arranque entra por el plan B del PreInvocation (si está cableado) o por el carril PULL",
        ),
        "PreInvocation" => t(
            "hook_antigravity_pre",
            "Hook Antigravity PreInvocation (bloque de turno + plan B del arranque)",
            "cableado → bloque de turno en la primera llamada de cada turno, toques pendientes tras una tool y arranque de respaldo si SessionStart no disparó",
            "no cableado → sin bloque de turno, sin entrega de toques y sin arranque de respaldo",
        ),
        "PostToolUse" => t(
            "hook_antigravity_tool",
            "Hook Antigravity PostToolUse (toques tras una tool)",
            "cableado → tras un fallo o una lectura deja el toque en el buzón de la conversación y lo entrega el PreInvocation siguiente",
            "no cableado → los toques de recall tras un error o una lectura no se mecanizan",
        ),
        "Stop" => t(
            "hook_antigravity_stop",
            "Hook Antigravity Stop (cierre de turno)",
            "cableado → anota cada cierre de turno en el canary (conversación y razón); nunca lo bloquea ni añade recordatorios",
            "no cableado → los cierres de turno no se anotan",
        ),
        otro => (
            format!("hook_antigravity_{}", a_minusculas(otro)),
            format!("Hook Antigravity {otro}"),
            "cableado".to_string(),
            format!("no cableado; {reejecuta}"),
        ),
    }
}

/// Estado del toque en el hombro (`estadoToque`): cableado, o no y POR QUÉ. `reparable` = ejecutar
/// el instalador lo arregla (lleva su remedio).
fn estado_toque(cableado: bool, despertar: bool, version: Option<&str>) -> (Estado, String, bool) {
    if cableado {
        return (
            Estado::Ok,
            "cableado → el oído despierta la sesión a la hora de una pendiente que lo pidió y al reponerse el límite de uso".to_string(),
            false,
        );
    }
    if !despertar {
        return (
            Estado::Aviso,
            "no cableado: apagado por configuración (ENGRAM_WAKE=0); las pendientes vencidas afloran solo en el siguiente mensaje".to_string(),
            false,
        );
    }
    match version {
        None => (
            Estado::Aviso,
            "no cableado: no se ha podido detectar la versión de Claude Code (el instalador la comprueba también con `claude --version`); ejecuta el instalador".to_string(),
            true,
        ),
        Some(v) if compara_version(v, CLAUDE_CODE_MIN_TOQUE) == Ordering::Less => (
            Estado::Aviso,
            format!("no cableado: Claude Code {v} es anterior a {CLAUDE_CODE_MIN_TOQUE}, la mínima con la que el toque está verificado; actualiza Claude Code y ejecuta el instalador"),
            false,
        ),
        Some(_) => (
            Estado::Aviso,
            format!(
                "no cableado: falta ejecutar el instalador ({}) para activarlo",
                Remedio::hooks().orden_manual()
            ),
            true,
        ),
    }
}

/// Órdenes propias aún en forma vieja (por dónde están) y cuántas hay ya en forma nueva.
#[derive(Default)]
struct Recuento {
    pendientes: Vec<String>,
    nuevas: usize,
}

impl Recuento {
    /// Cuenta `orden`: pendiente si lanza un guion de Node de Engram, sea de la carpeta que sea;
    /// nueva solo si es de esta instalación (`contarOrden`).
    ///
    /// Por qué la pendiente no se filtra por carpeta: un hook que arranca la 4.x de OTRA raíz (la
    /// trasladada) guarda en la base vieja igual que uno de esta; con el filtro de `propias.es` el
    /// aviso de migración salía en verde con la 4.x aún cableada. Lo «nuevo» sí exige ser de esta
    /// instalación: el ejecutable de otra no es el que este motor verifica.
    fn contar(&mut self, propias: &Propias, donde: &str, orden: &str) {
        if es_orden_pendiente(orden) {
            self.pendientes.push(donde.to_string());
        } else if propias.es(orden)
            && reconocer_hook_propio(orden).is_some_and(|h| h.forma == Forma::Ejecutable)
        {
            self.nuevas += 1;
        }
    }
}

/// Las comprobaciones de los clientes, en el orden de Node.
pub(super) fn clientes(mundo: &Mundo, informe: &mut Informe) {
    let propias = Propias::de(&mundo.raiz);
    let en_hogar = |partes: &[&str]| {
        mundo
            .hogar
            .as_ref()
            .map(|h| partes.iter().fold(h.clone(), |r, p| r.join(p)))
    };
    let ajustes_globales = en_hogar(&[".claude", "settings.json"]);
    let ajustes_proyecto = mundo.cwd.join(".claude").join("settings.json");
    let global = ajustes_globales.as_deref().and_then(HooksClaude::leer);
    let proyecto = HooksClaude::leer(&ajustes_proyecto);
    let comandos = |ev: &str| -> Vec<&String> {
        [&global, &proyecto]
            .into_iter()
            .flatten()
            .flat_map(|h| h.de(ev))
            .collect()
    };

    let mut recuento = Recuento::default();
    for ev in EVENTOS_CLAUDE {
        for c in comandos(ev) {
            recuento.contar(&propias, ev, c);
        }
    }
    for ruta in [
        ajustes_globales.as_deref(),
        Some(ajustes_proyecto.as_path()),
    ]
    .into_iter()
    .flatten()
    {
        if let Some(linea) = linea_de_estado(ruta) {
            let es_la_nuestra = reconocer_hook_propio(&linea)
                .and_then(|h| h.guion)
                .as_deref()
                == Some(GUION_LINEA_ESTADO);
            if es_la_nuestra {
                recuento.contar(&propias, "statusLine", &linea);
            }
        }
    }
    // El servidor MCP registrado cuenta como una orden más: forma vieja (`node …/src/server.js`)
    // = pendiente; nueva (`…/bin/engram mcp`) = orden al día que exige el ejecutable.
    // Antigravity guarda su servidor MCP en su propio fichero: sin mirarlo, una instalación
    // trasladada con ese cliente aún en Node salía «todo en verde» (el rótulo nombra cliente y
    // fichero, porque `mcp_config.json` a secas no dice de quién es).
    let servidores = [
        (
            Some(mundo.cwd.join(".mcp.json")),
            "servidor MCP (.mcp.json)".to_string(),
        ),
        (
            en_hogar(&[".claude.json"]),
            "servidor MCP (.claude.json)".to_string(),
        ),
        (
            en_hogar(&RUTA_BAJO_HOME),
            "servidor MCP (Antigravity, mcp_config.json)".to_string(),
        ),
    ];
    for (ruta, rotulo) in servidores {
        let Some(ruta) = ruta else { continue };
        match entrada_mcp(&ruta).as_ref().and_then(reconocer_servidor_mcp) {
            Some(Forma::Node) => recuento.pendientes.push(rotulo),
            Some(Forma::Ejecutable) => recuento.nuevas += 1,
            None => {}
        }
    }

    for h in &HOOKS_CLAUDE {
        let cableado = propias.alguna(comandos(h.evento));
        informe.anadir(
            h.id,
            h.etiqueta,
            if cableado { Estado::Ok } else { h.si_falta },
            if cableado { h.cableado } else { h.sin_cablear }.to_string(),
            (!cableado && h.remedio).then(Remedio::hooks),
        );
    }

    // Freno de las capas de preferencias: el hook puede estar cableado pero con el matcher de la
    // 5.0.0, que no dispara para `Write`/`Edit`. Solo añade una línea si hay algo que decir, para
    // que el informe de una instalación al día siga siendo el de siempre.
    guardas_cableadas(&[&global, &proyecto], &propias, informe);

    // Toque en el hombro (oído en `Stop` + aviso de límite en `StopFailure`): una mejora. Por
    // GUION y no por texto, porque ya los atiende el ejecutable. La versión de Claude Code se lee
    // solo de disco: desde el demonio no se lanzan procesos.
    let con_guion = |ev: &str, guion: &str| {
        comandos(ev).into_iter().any(|c| {
            reconocer_hook_propio(c).and_then(|h| h.guion).as_deref() == Some(guion)
                && propias.es(c)
        })
    };
    let toque =
        con_guion("Stop", "hook-oido.js") && con_guion("StopFailure", "hook-stopfailure.js");
    let despertar = interpretar_bool(mundo.config.texto("ENGRAM_WAKE"), true);
    let version = (!toque && despertar)
        .then(|| {
            mundo
                .hogar
                .as_ref()
                .and_then(|h| version_claude_en_disco(&h.to_string_lossy()))
        })
        .flatten();
    let (estado, detalle, reparable) = estado_toque(toque, despertar, version.as_deref());
    informe.anadir(
        "hook_toque",
        "Toque en el hombro (Stop + StopFailure)",
        estado,
        detalle,
        reparable.then(Remedio::hooks),
    );

    antigravity(mundo, &propias, &mut recuento, informe);
    migracion(mundo, &recuento, informe);
    extension_de_vscode(mundo, informe);
}

/// Aviso si el matcher instalado de `PreToolUse` o de `PostToolUse` no dispara el hook para alguna
/// herramienta que las guardas de las capas necesitan. Une los `settings.json` global y de proyecto
/// (el hook puede estar en cualquiera). Un evento sin hook nuestro no se avisa aquí: ya lo dice la
/// comprobación de ese hook.
fn guardas_cableadas(ajustes: &[&Option<HooksClaude>], propias: &Propias, informe: &mut Informe) {
    let mut faltas = Vec::new();
    for (fase, evento) in [(Fase::Antes, "PreToolUse"), (Fase::Despues, "PostToolUse")] {
        let grupos = ajustes
            .iter()
            .copied()
            .flatten()
            .flat_map(|h| h.grupos_de(evento));
        if let Some(sin) = herramientas_sin_cubrir(grupos, propias, fase) {
            if !sin.is_empty() {
                faltas.push(format!("{evento}: {}", sin.join(", ")));
            }
        }
    }
    if faltas.is_empty() {
        return;
    }
    informe.anadir(
        "hook_guardas",
        "Freno de capas (matchers de PreToolUse y PostToolUse)",
        Estado::Aviso,
        format!(
            "el matcher instalado no dispara el hook para {}; ejecuta el instalador ({}) para actualizar el cableado",
            faltas.join("; "),
            Remedio::hooks().orden_manual()
        ),
        Some(Remedio::hooks()),
    );
}

/// La extensión de VS Code de Engram en cada editor en uso: aviso por editor si falta, es más vieja
/// que el motor o es de la 4.x (esta puede volver a arrancar la 4.x y deshacer el traslado). Solo
/// añade comprobaciones si las hay (sin ellas, el informe es el de siempre). Aviso y no fallo: no
/// rompe el motor, pero el cierre no puede decir «todo en verde» con ella rota o ausente. Los
/// textos son del dueño del paso (`extension_editor`).
fn extension_de_vscode(mundo: &Mundo, informe: &mut Informe) {
    if !mundo.revisa_extension_de_editor {
        return;
    }
    let (Some(hogar), Some(propia)) = (
        &mundo.hogar,
        mundo
            .version_esperada
            .as_deref()
            .and_then(|v| Version::leer(v).ok())
            .or_else(|| Version::del_ejecutable().ok()),
    ) else {
        return;
    };
    for (id, etiqueta, detalle) in
        extension_editor::avisos_de_salud(&hogar.to_string_lossy(), &mundo.raiz, propia)
    {
        informe.anadir(&id, &etiqueta, Estado::Aviso, detalle, None);
    }
}

/// Hooks de Antigravity (`~/.gemini/config/hooks.json`, comunes a sus tres superficies). Solo si
/// existe `~/.gemini`. Se recorre la MISMA lista con la que escribe el instalador y la forma de
/// cada evento la resuelve su lector (`estado_de`): un auditor con su propia copia de la
/// lista se queda atrás en cuanto el escritor crece (paridad de arranque, 31-10-2026).
fn antigravity(mundo: &Mundo, propias: &Propias, recuento: &mut Recuento, informe: &mut Informe) {
    let Some(gemini) = mundo.hogar.as_ref().map(|h| h.join(".gemini")) else {
        return;
    };
    if !gemini.exists() {
        return;
    }
    let bloque = bloque_antigravity(&gemini.join("config").join("hooks.json"));
    for hook in &HOOKS_ANTIGRAVITY {
        let (id, etiqueta, ok, ko) = textos_antigravity(hook.evento);
        let estado = estado_de(bloque.as_ref(), hook);
        let cableado = estado == EstadoHook::Cableado;
        informe.anadir(
            &id,
            &etiqueta,
            if cableado { Estado::Ok } else { Estado::Aviso },
            match estado {
                EstadoHook::Cableado => ok,
                EstadoHook::Ausente => ko,
                // Escrito pero inejecutable: se dice la causa en lugar del «reejecuta», que no
                // lo arreglaría (la ruta sigue teniendo espacios).
                EstadoHook::RutaConEspacios => "no cableado → la orden está escrita pero el ejecutable está en una ruta con espacios y Antigravity no admite comillas en el comando: mueve la instalación a una ruta sin espacios".to_string(),
            },
            None,
        );
    }
    // Para el recuento cuenta TODO handler con orden, tenga la forma que tenga.
    for hook in &HOOKS_ANTIGRAVITY {
        let entradas = bloque
            .as_ref()
            .and_then(|b| b.campo(hook.evento))
            .and_then(|v| v.como_lista())
            .unwrap_or_default();
        for g in entradas {
            let handlers = match g.campo("hooks").and_then(|v| v.como_lista()) {
                Some(l) => l.iter().collect::<Vec<_>>(),
                None => vec![g],
            };
            for h in handlers {
                if let Some(orden) = h.campo("command").and_then(|v| v.como_texto()) {
                    recuento.contar(propias, &format!("Antigravity {}", hook.evento), orden);
                }
            }
        }
    }
}

/// Migración al ejecutable: órdenes viejas pendientes (fallo: arrancan la 4.x y parten la memoria)
/// y el ejecutable instalado. Un ejecutable AUSENTE con órdenes nuevas cableadas es fallo:
/// cada uno de esos hooks fallaría en cada evento.
fn migracion(mundo: &Mundo, recuento: &Recuento, informe: &mut Informe) {
    let pendientes = &recuento.pendientes;
    let mut distintas: Vec<&str> = Vec::new();
    for p in pendientes {
        if !distintas.contains(&p.as_str()) {
            distintas.push(p);
        }
    }
    const ID: &str = "hooks_migrar";
    const ETIQUETA: &str = "Órdenes en forma vieja: hooks y servidor MCP (migración al ejecutable)";
    if pendientes.is_empty() {
        informe.anadir(
            ID,
            ETIQUETA,
            Estado::Ok,
            "ninguna orden propia lanza ya un guion de Node de un hook ni del servidor MCP"
                .to_string(),
            None,
        );
    } else {
        // Fallo y no aviso: una orden que aún lanza Node arranca la 4.x, que guarda en su base
        // vieja y no en esta (no hay fusión de corpus): la memoria queda partida sin que nadie
        // lo note. Es divergencia deliberada con Node, que lo dejaba en aviso. «Por hacer»: Engram
        // funciona, lo que falta lo hace el usuario (el instalador ya migró lo que sabe migrar).
        informe.anadir_por_hacer(
            ID,
            ETIQUETA,
            format!(
                "{} orden(es) siguen lanzando Node (hooks o servidor MCP: {}): reinstala para migrarlas al ejecutable ({})",
                pendientes.len(),
                distintas.join(", "),
                Remedio::hooks().orden_manual()
            ),
            Some(Remedio::hooks()),
        );
    }
    ejecutable(mundo, recuento.nuevas, informe);
}

fn ejecutable(mundo: &Mundo, nuevas: usize, informe: &mut Informe) {
    let ruta: &Path = &mundo.ejecutable;
    let esperada = mundo.version_esperada.as_deref();
    let existe = ruta.exists();
    let real = if existe {
        (mundo.version_de)(ruta)
    } else {
        None
    };
    let ok = real.is_some() && real.as_deref() == esperada;
    let estado = if ok {
        Estado::Ok
    } else if !existe && nuevas > 0 {
        Estado::Fallo
    } else {
        Estado::Aviso
    };
    let instalada = ruta.display();
    let detalle = match &real {
        Some(r) if ok => format!("instalado y de la versión del repositorio ({r})"),
        _ if !existe => format!(
            "no hay ejecutable en {instalada}{}: compílalo con `cargo build --release` y reinstala ({})",
            if nuevas > 0 {
                " pero hay hooks cableados hacia él"
            } else {
                ""
            },
            Remedio::hooks().orden_manual()
        ),
        None => format!("{instalada} no responde a `--version` (¿corrupto o de otra plataforma?): recompílalo y reinstala ({})", Remedio::hooks().orden_manual()),
        Some(r) => format!(
            "el ejecutable es de la versión {r} y el repositorio es la {}: recompila y reinstala ({})",
            esperada.unwrap_or("null"),
            Remedio::hooks().orden_manual()
        ),
    };
    informe.anadir(
        "ejecutable",
        "Ejecutable de Engram (bin/engram)",
        estado,
        detalle,
        (!ok).then(Remedio::hooks),
    );
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn toque_los_tres_motivos_y_el_cableado() {
        assert_eq!(estado_toque(true, false, None).0, Estado::Ok);
        let (e, d, r) = estado_toque(false, false, Some("9.9.9"));
        assert!(e == Estado::Aviso && !r && d.contains("ENGRAM_WAKE=0"));
        let (_, d, r) = estado_toque(false, true, None);
        assert!(r && d.contains("no se ha podido detectar"));
        let (_, d, r) = estado_toque(false, true, Some("2.1.331"));
        assert!(!r && d.contains("Claude Code 2.1.331 es anterior a 2.1.332"));
        let (_, d, r) = estado_toque(false, true, Some("2.1.332"));
        assert!(r && d.contains("falta ejecutar el instalador"));
    }

    /// Mundo de pruebas en `base`: hogar, proyecto y raíz temporales, sin tocar nada real.
    fn mundo_en(base: &std::path::Path) -> Mundo {
        let (hogar, cwd, raiz) = (base.join("home"), base.join("ws"), base.join("raiz"));
        std::fs::create_dir_all(&hogar).unwrap();
        std::fs::create_dir_all(&cwd).unwrap();
        Mundo {
            config: crate::config::Config::desde_pares(Vec::<(String, String)>::new()),
            ejecutable: raiz.join("bin").join("engram"),
            raiz,
            hogar: Some(hogar),
            cwd,
            corpus: None,
            version_esperada: None,
            version_de: std::sync::Arc::new(|_| None),
            revisa_extension_de_editor: true,
            proyectos_extra: Vec::new(),
            revisa_traslado: false,
            traslado: std::sync::Arc::new(|_| super::super::mundo::Traslado::SinSello),
            arranque: std::sync::Arc::new(|| super::super::arranque::Arranque::SinProblema),
            medicion: std::sync::Arc::new(|| None),
            permisos: std::sync::Arc::new(Vec::new),
            base_en_disco_de_windows: None,
        }
    }

    /// Escribe el `mcp_config.json` de Antigravity del `hogar` del mundo.
    fn escribir_mcp_config(mundo: &Mundo, texto: &str) {
        let ruta = RUTA_BAJO_HOME
            .iter()
            .fold(mundo.hogar.clone().unwrap(), |r, p| r.join(p));
        std::fs::create_dir_all(ruta.parent().unwrap()).unwrap();
        std::fs::write(ruta, texto).unwrap();
    }

    fn migracion_de(mundo: &Mundo) -> (Estado, String) {
        let mut informe = Informe::default();
        clientes(mundo, &mut informe);
        let c = informe
            .comprobaciones
            .iter()
            .find(|c| c.id == "hooks_migrar")
            .unwrap();
        (c.estado, c.detalle.clone())
    }

    /// Un servidor MCP de Antigravity que sigue lanzando Node tras un traslado sale como FALLO y el
    /// detalle nombra el cliente y el fichero; ya migrado, vuelve a verde.
    #[test]
    fn el_mcp_de_antigravity_en_node_sale_como_fallo() {
        let base = std::env::temp_dir().join(format!("engram-salud-ag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let mundo = mundo_en(&base);
        assert_eq!(
            migracion_de(&mundo).0,
            Estado::Ok,
            "sin fichero, todo en verde"
        );
        escribir_mcp_config(
            &mundo,
            r#"{"mcpServers":{"engram":{"command":"node","args":["C:\\viejo\\src\\server.js"]}}}"#,
        );
        let (estado, detalle) = migracion_de(&mundo);
        assert_eq!(estado, Estado::Fallo);
        let mut informe = Informe::default();
        clientes(&mundo, &mut informe);
        assert!(
            informe.por_hacer().iter().any(|c| c.id == "hooks_migrar"),
            "es algo por hacer, no una validación rota"
        );
        assert!(
            detalle.contains("servidor MCP (Antigravity, mcp_config.json)"),
            "{detalle}"
        );
        escribir_mcp_config(
            &mundo,
            r#"{"mcpServers":{"engram":{"command":"C:\\Engram\\bin\\engram.exe","args":["mcp"]}}}"#,
        );
        assert_eq!(migracion_de(&mundo).0, Estado::Ok);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Escribe los ajustes globales de Claude Code del `hogar` del mundo con un hook `Stop`.
    fn escribir_hook_global(mundo: &Mundo, orden: &str) {
        let ruta = mundo.hogar.clone().unwrap().join(".claude");
        std::fs::create_dir_all(&ruta).unwrap();
        let orden = orden.replace('\\', "\\\\").replace('"', "\\\"");
        std::fs::write(
            ruta.join("settings.json"),
            format!(
                r#"{{"hooks":{{"Stop":[{{"hooks":[{{"type":"command","command":"{orden}"}}]}}]}}}}"#
            ),
        )
        .unwrap();
    }

    /// Un hook que arranca la 4.x de OTRA carpeta (la trasladada) sale como pendiente aunque no
    /// sea de esta instalación; uno del ejecutable de otra carpeta no cuenta ni como pendiente ni
    /// como nuevo, y una orden ajena es verde.
    #[test]
    fn un_hook_de_node_de_otra_carpeta_es_pendiente() {
        let base = std::env::temp_dir().join(format!("engram-salud-nodo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let mundo = mundo_en(&base);
        escribir_hook_global(&mundo, "node \"C:/MiEngram/bin/hook-stop.js\"");
        let (estado, detalle) = migracion_de(&mundo);
        assert_eq!(estado, Estado::Fallo, "{detalle}");
        assert!(detalle.contains("Stop"), "{detalle}");
        escribir_hook_global(&mundo, "\"/otra/bin/engram\" hook stop");
        assert_eq!(migracion_de(&mundo).0, Estado::Ok);
        escribir_hook_global(&mundo, "node /x/otro/notify.js");
        assert_eq!(migracion_de(&mundo).0, Estado::Ok);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Un editor en uso con la extensión de la 4.x, sin ella o más vieja sale como aviso por
    /// editor (el cierre no puede decir «todo en verde»); con la del motor, nada. Perfil falso.
    #[test]
    fn la_extension_de_vscode_sale_como_aviso_por_editor() {
        let base = std::env::temp_dir().join(format!("engram-salud-ext-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let mut mundo = mundo_en(&base);
        mundo.version_esperada = Some("5.0.0".into());
        let ext = |ed: &str, n: &str| {
            std::fs::create_dir_all(base.join("home").join(ed).join("extensions").join(n)).unwrap();
        };
        let ids = |m: &Mundo| {
            let mut i = Informe::default();
            clientes(m, &mut i);
            i.comprobaciones
                .into_iter()
                .filter(|c| c.id.starts_with("extension_"))
                .map(|c| (c.id, c.estado))
                .collect::<Vec<_>>()
        };
        assert!(ids(&mundo).is_empty());
        ext(".vscode", "sugo-labs.sugo-engram-0.9.1");
        ext(".cursor", "otra.cosa-1.0.0");
        assert_eq!(
            ids(&mundo),
            [
                ("extension_code".to_string(), Estado::Aviso),
                ("extension_cursor".to_string(), Estado::Aviso)
            ]
        );
        ext(".vscode", "sugo-labs.sugo-engram-5.0.0-win32-x64");
        ext(".cursor", "sugo-labs.sugo-engram-5.0.0");
        assert!(ids(&mundo).is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Mundo con la raíz de la instalación en `C:\Engram` (la de [`entorno_de_instalacion`]) y los
    /// ajustes globales de Claude Code en el hogar temporal.
    fn mundo_con_ajustes(base: &std::path::Path, ajustes: &str) -> Mundo {
        let mut mundo = mundo_en(base);
        mundo.raiz = std::path::PathBuf::from("C:\\Engram");
        let carpeta = mundo.hogar.clone().unwrap().join(".claude");
        std::fs::create_dir_all(&carpeta).unwrap();
        std::fs::write(carpeta.join("settings.json"), ajustes).unwrap();
        mundo
    }

    /// Entorno del instalador sobre la raíz `C:\Engram`: lo mínimo para pedirle los hooks que cablearía.
    fn entorno_de_instalacion() -> crate::instalador::entorno::Entorno {
        use crate::instalador::entorno::{Entorno, Reloj};
        Entorno {
            plataforma: crate::tuberia::Plataforma::Windows,
            home: "C:\\h".into(),
            cwd: "C:\\w".into(),
            cwd_origen: "C:\\w".into(),
            raiz: "C:\\Engram".into(),
            variables: Default::default(),
            reloj: Reloj::Sistema,
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(crate::inferencia::dispositivo::Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: extension_editor::MundoEditores::de_prueba(),
            path_usuario: crate::instalador::orden_en_path::MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "1".into(),
        }
    }

    fn aviso_de_guardas(mundo: &Mundo) -> Option<String> {
        let mut informe = Informe::default();
        clientes(mundo, &mut informe);
        informe
            .comprobaciones
            .iter()
            .find(|c| c.id == "hook_guardas")
            .map(|c| c.detalle.clone())
    }

    /// Criterio 22: con los hooks de la 5.0.0 (matcher solo de los reflejos) `salud` AVISA de qué
    /// herramientas no se disparan; tras reconciliar con lo que cablea el instalador de ahora, el
    /// aviso desaparece sin pasos manuales; y con un matcher viejo sin reconciliar vuelve a avisar.
    #[test]
    fn salud_avisa_del_matcher_de_la_5_0_0_y_lo_confirma_tras_reconciliar() {
        use crate::adn::Adn;
        use crate::instalador::hooks_claude::{fusionar_hooks, hooks_claude_code};
        use crate::json::{escribir, leer, Valor};

        let base = std::env::temp_dir().join(format!("engram-salud-gu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let entorno = entorno_de_instalacion();
        let adn = Adn::cargar(&crate::hooks::genoma::ruta_genoma(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".."),
        ))
        .unwrap();
        let deseados = hooks_claude_code(&entorno, &adn, false);

        // 5.0.0: los mismos hooks, pero con el matcher de solo los reflejos.
        let mut antiguos = deseados.clone();
        for (evento, defs) in &mut antiguos {
            for d in defs.iter_mut() {
                if evento == "PreToolUse" {
                    d.matcher = Some("Read|Grep|Glob|WebFetch|WebSearch".into());
                }
                if evento == "PostToolUse" {
                    d.matcher = Some("Read|WebFetch|Grep|Glob".into());
                }
            }
        }
        let Valor::Objeto(mut ajustes) = leer("{}").unwrap() else {
            panic!()
        };
        fusionar_hooks("s", &mut ajustes, &antiguos).unwrap();
        let mundo = mundo_con_ajustes(&base, &escribir(&Valor::Objeto(ajustes.clone())).unwrap());
        let aviso = aviso_de_guardas(&mundo).expect("con el matcher de la 5.0.0 debe avisar");
        assert!(
            aviso.contains(
                "PreToolUse: Write, Edit, MultiEdit, NotebookEdit, mcp__engram__set_preference"
            ),
            "{aviso}"
        );
        assert!(
            aviso.contains("PostToolUse: mcp__engram__get_preferences"),
            "{aviso}"
        );

        // Actualizar: la reconciliación reescribe el matcher y salud lo confirma (sin línea).
        let cambios = fusionar_hooks("s", &mut ajustes, &deseados)
            .unwrap()
            .cambios;
        assert!(cambios >= 2, "debe reescribir los dos matchers");
        let mundo = mundo_con_ajustes(&base, &escribir(&Valor::Objeto(ajustes.clone())).unwrap());
        assert_eq!(aviso_de_guardas(&mundo), None);

        // Un matcher viejo sin reconciliar solo en PostToolUse avisa de ese evento y no del otro.
        let mut a_medias = deseados.clone();
        for (evento, defs) in &mut a_medias {
            if evento == "PostToolUse" {
                for d in defs.iter_mut() {
                    d.matcher = Some("Read".into());
                }
            }
        }
        let Valor::Objeto(mut ajustes) = leer("{}").unwrap() else {
            panic!()
        };
        fusionar_hooks("s", &mut ajustes, &a_medias).unwrap();
        let mundo = mundo_con_ajustes(&base, &escribir(&Valor::Objeto(ajustes)).unwrap());
        let aviso = aviso_de_guardas(&mundo).unwrap();
        assert!(
            !aviso.contains("PreToolUse") && aviso.contains("PostToolUse"),
            "{aviso}"
        );

        // Sin matcher (todas las herramientas) o sin hook nuestro no hay nada que avisar aquí.
        let mundo = mundo_con_ajustes(
            &base,
            r#"{"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"\"C:\\Engram\\bin\\engram.exe\" hook pretooluse"}]}]}}"#,
        );
        assert_eq!(aviso_de_guardas(&mundo), None);
        let mundo = mundo_con_ajustes(
            &base,
            r#"{"hooks":{"PreToolUse":[{"matcher":"Read","hooks":[{"type":"command","command":"mi-script"}]}]}}"#,
        );
        assert_eq!(aviso_de_guardas(&mundo), None);
        let _ = std::fs::remove_dir_all(&base);
    }
    #[test]
    fn todo_evento_de_antigravity_tiene_texto_propio() {
        for h in &HOOKS_ANTIGRAVITY {
            assert_ne!(textos_antigravity(h.evento).2, "cableado", "{}", h.evento);
        }
    }
}
