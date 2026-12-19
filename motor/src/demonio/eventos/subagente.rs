//! `SubagentStart` (`runSubagentStartHook` de Node): lo que un subagente necesita ANTES de su primer
//! token, en dos piezas independientes. Sin matches pero con un agente sin `CLAUDE.md`, el hook
//! inyecta igualmente las preferencias.
//!
//! 1. RECALL COARSE del corpus. La señal es el tipo de agente y el proyecto, no la tarea (el
//!    contrato del evento no incluye el prompt de delegación), así que se exige más proximidad que
//!    al hook de turno para no meter ruido en un contexto que no pidió memoria. Es la MISMA tubería
//!    que la herramienta `recall` (`recuperar_con_vector`); el render es el del hook.
//! 2. PREFERENCIAS del usuario, SOLO si el agente arranca sin `CLAUDE.md` (agentes integrados y
//!    definiciones con `omitClaudeMd`): el resto ya las recibe por el espejo, y repetirlas sería
//!    pagar por lo que ya está dicho. Según `ENGRAM_SUBAGENT_PREFS`: `auto` (en línea si caben
//!    bajo el tope del evento, si no el puntero), `inline`, `pointer`, `off`.
//!
//! Por qué NO se reutiliza el arranque de sesión para las preferencias: ese toca la tabla de
//! sesiones y el `session_id` de este evento es el de la conversación PADRE; invocarlo contaría el
//! nacimiento de cada subagente como un turno del usuario y fabricaría arranques falsos.
//!
//! Divergencia D-117: la sección de la Colmena (recall federado del subagente) no se compone aquí;
//! el demonio de Rust aún no tiene red de colmena, y la respuesta es la de un nodo sin ella (el
//! bloque local, como en un demonio de Node sin nodo).
//!
//! Puerta pública: [`subagent_start`].

use super::{EntornoEvento, Entrada};
use crate::agentes::carga_claude_md;
use crate::almacen::preferencias::leer_conjunto;
use crate::almacen::recuperacion::topics_distintos;
use crate::compat_js::{a_cadena_js, es_verdadero_js, longitud_utf16, recortar_js};
use crate::formato::preferencias::render_base_e_indice;
use crate::formato::spark::{render_bloque, OpcionesRender};
use crate::herramientas::contexto::Base;
use crate::herramientas::recall::comun::recuperar_con_vector;
use crate::json::{escribir, objeto, Objeto, Valor};
use crate::recall::{OpcionesRecall, DELTA_TOPIC_PREDETERMINADO};
use crate::rutas::directorio_personal;
use crate::vocabulario::topic_boost::{detectar_topics_activos, OpcionesBoost};
use std::path::Path;

/// Longitud mínima de la señal para hacer recall.
const LONGITUD_MINIMA_SENAL: usize = 4;
// El tope de salida por evento del cliente lo posee `arranque`: pasarse no da error, TRUNCA, y
// unas preferencias cortadas a media frase son peores que no mandarlas.
use super::arranque::TOPE_DE_SALIDA;

/// Puntero para un subagente sin `CLAUDE.md`: dice el PORQUÉ, porque un subagente no sabe que él,
/// a diferencia de la conversación principal, no ha recibido las preferencias.
const PUNTERO_PREFERENCIAS: &str = "## 🎯 Preferencias del usuario — NO están en tu contexto\n\nEste agente arranca SIN los ficheros CLAUDE.md del usuario y del proyecto, así que el\nespejo de preferencias que normalmente entra por ahí NO te ha llegado, y no caben aquí\n(el canal de este evento tiene un tope de tamaño y se truncarían). CÁRGALAS TÚ, antes de\nempezar a trabajar: `get_preferences()` del MCP `engram` (esa vía no está capada). Las reglas\npor tema (un lenguaje, por ejemplo) van en capas aparte: antes de escribir ficheros de un tema, pide\nsu capa con `get_preferences(capa: \"<nombre>\")`; el motor te devuelve sin ejecutar la escritura\nsi no la has cargado TÚ, aunque la sesión principal ya la tenga. Si esa herramienta no figura\nentre las tuyas, hazlo constar en tu informe final.";

/// Cabecera de las preferencias cuando SÍ caben en línea. Dice que no se recarguen por tool: sin
/// esa línea el agente paga dos veces lo mismo.
const CABECERA_EN_LINEA: &str = "## 🎯 Preferencias del usuario\n\nEste agente arranca SIN los ficheros CLAUDE.md del usuario y del proyecto, así que sus\npreferencias viajan COMPLETAS aquí abajo: NO llames a `get_preferences` para cargarlas\n(solo para pedir una capa por tema con `get_preferences(capa: \"<nombre>\")` antes de escribir\nficheros de ese tema: el motor devuelve sin ejecutar la escritura si no la has cargado TÚ).";

/// La consulta del recall: tarea explícita (si el contrato la incluyera), tipo de agente y nombre
/// de proyecto (último segmento no vacío del `cwd`).
fn consulta_de_subagente(entrada: &Entrada<'_>) -> String {
    let mut partes: Vec<String> = Vec::new();
    // `prompt || task || description`: el PRIMER valor verdadero decide aunque no sea texto.
    let tarea = ["prompt", "task", "description"]
        .iter()
        .filter_map(|c| entrada.campo(c))
        .find(|v| es_verdadero_js(v));
    if let Some(Valor::Texto(t)) = tarea {
        let t = recortar_js(t);
        if !t.is_empty() {
            partes.push(t.to_string());
        }
    }
    if let Some(a) = entrada.campo("agent_type").filter(|v| es_verdadero_js(v)) {
        partes.push(format!("Agente {}", a_cadena_js(a)));
    }
    if let Some(c) = entrada.campo("cwd").filter(|v| es_verdadero_js(v)) {
        let cwd = a_cadena_js(c);
        if let Some(ultimo) = cwd.split(['/', '\\']).rfind(|s| !s.is_empty()) {
            partes.push(format!("proyecto {ultimo}"));
        }
    }
    recortar_js(&partes.join(". ")).to_string()
}

/// Las opciones del recall coarse del subagente.
fn opciones<B: Base>(e: &EntornoEvento<'_, B>, consulta: &str) -> Result<Objeto, String> {
    let c = e.config;
    // Por el lector único ([`crate::config::Config::numero`]): rango del catálogo o el defecto,
    // con aviso. 0,80 es un punto por encima del hook de turno: la consulta es más gruesa y se
    // exige más proximidad.
    let umbral = c.numero("MCP_MEMORY_SUBAGENT_THRESHOLD").unwrap_or(0.80);
    let mut o = Objeto::new();
    o.insertar(
        "top_k",
        Valor::Numero(c.numero("MCP_MEMORY_SUBAGENT_TOP_K").unwrap_or(6.0)),
    );
    o.insertar("threshold", Valor::Numero(umbral));
    o.insertar("order_by", Valor::Texto("similarity".to_string()));
    o.insertar("weights", Valor::Objeto(Objeto::new()));
    // No inflar el keep-alive por una inyección a un subagente.
    o.insertar("refresh", Valor::Booleano(false));
    if c.texto("MCP_MEMORY_HOOK_TOPIC_BOOST") != Some("0") {
        let topics = e
            .base
            .con(|a| a.leer(|l| topics_distintos(l, false)))
            .map_err(|x| x.mensaje_cliente())?;
        let refs: Vec<&str> = topics.iter().map(String::as_str).collect();
        let activos = detectar_topics_activos(consulta, &refs, &OpcionesBoost::default());
        if !activos.is_empty() {
            // El defecto numérico es de `recall::refuerzo_topic`: repetirlo como texto aquí lo
            // dejaría desfasado si cambia.
            let delta = c
                .numero("MCP_MEMORY_HOOK_TOPIC_BOOST_DELTA")
                .unwrap_or(DELTA_TOPIC_PREDETERMINADO);
            o.insertar(
                "topic_boost",
                objeto([
                    (
                        "topics",
                        Valor::Lista(activos.into_iter().map(|t| Valor::Texto(t.topic)).collect()),
                    ),
                    ("delta", Valor::Numero(delta)),
                ]),
            );
        }
    }
    Ok(o)
}

/// El bloque de preferencias, o `None` si no procede.
fn bloque_de_preferencias<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
    usados: usize,
) -> Result<Option<String>, String> {
    let modo = e
        .config
        .texto("ENGRAM_SUBAGENT_PREFS")
        .filter(|t| !t.is_empty())
        .unwrap_or("auto")
        .to_lowercase();
    if modo == "off" {
        return Ok(None);
    }
    let tipo = entrada
        .campo("agent_type")
        .filter(|v| es_verdadero_js(v))
        .map(a_cadena_js)
        .unwrap_or_default();
    let cwd = entrada
        .campo("cwd")
        .filter(|v| es_verdadero_js(v))
        .map(a_cadena_js);
    let home = directorio_personal(e.config);
    let carga = carga_claude_md(
        &tipo,
        cwd.as_deref().map(Path::new),
        home.as_deref().map(Path::new),
    )
    .map_err(|x| x.to_string())?;
    if carga.carga {
        // Ya las tiene por CLAUDE.md: repetirlas es doble pago.
        return Ok(None);
    }
    if modo == "pointer" {
        return Ok(Some(PUNTERO_PREFERENCIAS.to_string()));
    }
    let conjunto = e
        .base
        .con(|a| a.leer(leer_conjunto))
        .map_err(|x| x.mensaje_cliente())?;
    let en_linea = format!("{CABECERA_EN_LINEA}\n\n{}", render_base_e_indice(&conjunto));
    if modo == "inline" {
        return Ok(Some(en_linea));
    }
    // `auto`: el separador entre bloques también ocupa, se contabiliza con holgura.
    Ok(Some(
        if usados + longitud_utf16(&en_linea) + 16 <= TOPE_DE_SALIDA {
            en_linea
        } else {
            PUNTERO_PREFERENCIAS.to_string()
        },
    ))
}

/// Hook `SubagentStart`: el JSON `hookSpecificOutput` con los bloques, o vacío si no hay nada.
pub fn subagent_start<B: Base>(e: &EntornoEvento<'_, B>, entrada: &Entrada<'_>) -> String {
    // Interruptor estricto: solo `1` lo apaga.
    if e.config.texto("ENGRAM_SUBAGENT_HOOK_DISABLE") == Some("1") {
        return String::new();
    }
    let consulta = consulta_de_subagente(entrada);
    let mut bloques: Vec<String> = Vec::new();
    if longitud_utf16(&consulta) >= LONGITUD_MINIMA_SENAL {
        match recall_grueso(e, &consulta) {
            Ok(Some(b)) => bloques.push(b),
            Ok(None) => {}
            Err(m) => e.avisar(format!("[engram hook] recall de subagente omitido: {m}")),
        }
    }
    let usados = longitud_utf16(&bloques.join("\n\n"));
    // Aislado a propósito: un fallo aquí (definición ilegible) no le cuesta al subagente el bloque
    // de memoria que ya tiene.
    match bloque_de_preferencias(e, entrada, usados) {
        Ok(Some(b)) => bloques.push(b),
        Ok(None) => {}
        Err(m) => e.avisar(format!(
            "[engram hook] preferencias de subagente omitidas: {m}"
        )),
    }
    if bloques.is_empty() {
        return String::new();
    }
    let salida = objeto([(
        "hookSpecificOutput",
        objeto([
            ("hookEventName", Valor::Texto("SubagentStart".to_string())),
            (
                "additionalContext",
                Valor::Texto(bloques.join("\n\n---\n\n")),
            ),
        ]),
    )]);
    escribir(&salida).unwrap_or_default()
}

/// El recall coarse y su render; `None` sin coincidencias.
fn recall_grueso<B: Base>(
    e: &EntornoEvento<'_, B>,
    consulta: &str,
) -> Result<Option<String>, String> {
    let opts = opciones(e, consulta)?;
    // Embeber va fuera del cerrojo del almacén.
    let vector = e
        .consultas
        .vector_de_consulta(consulta)
        .map_err(|x| x.to_string())?;
    let r = recuperar_con_vector(
        e.base,
        &vector,
        consulta,
        &OpcionesRecall::desde_js(&opts),
        &e.herramientas.recall.motor,
        e.ahora,
    )?;
    if r.avisos.alguno() {
        e.avisar(format!("[engram] recall degradado: {}", r.avisos));
    }
    if r.filas.is_empty() {
        return Ok(None);
    }
    let sparks: Vec<_> = r.filas.iter().map(|f| f.a_spark()).collect();
    Ok(Some(render_bloque(
        &sparks,
        &OpcionesRender::default(),
        &e.herramientas.recall.formato,
        e.ahora as f64,
    )))
}
