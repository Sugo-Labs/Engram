//! `SubagentStart` (`runSubagentStartHook` de Node): lo que un subagente necesita ANTES de su primer
//! token, en dos piezas independientes.
//!
//! 1. COSECHA ([`TEXTO_COSECHA`]), siempre y PRIMERA: pide al subagente que cierre su informe con
//!    los aprendizajes candidatos. Va al arranque y no al cierre porque una instrucción inyectada al
//!    cerrar hace que el subagente responda otra vez y esa segunda respuesta sustituye a su informe.
//!    Va delante para que un truncado por el tope del evento nunca se la lleve.
//! 2. PREFERENCIAS del usuario, SOLO si el agente arranca sin `CLAUDE.md` (agentes integrados y
//!    definiciones con `omitClaudeMd`): el resto ya las recibe por el espejo, y repetirlas sería
//!    pagar por lo que ya está dicho. Según `ENGRAM_SUBAGENT_PREFS`: `auto` (en línea si caben
//!    bajo el tope del evento, si no el puntero), `inline`, `pointer`, `off`.
//!
//! El arranque no consulta el corpus ni embebe: el contrato del evento no trae el prompt de
//! delegación, así que no hay una señal de tarea con la que recuperar nada útil.
//!
//! Por qué NO se reutiliza el arranque de sesión para las preferencias: ese toca la tabla de
//! sesiones y el `session_id` de este evento es el de la conversación PADRE; invocarlo contaría el
//! nacimiento de cada subagente como un turno del usuario y fabricaría arranques falsos.
//!
//! Puerta pública: [`subagent_start`], [`TEXTO_COSECHA`].

use super::{EntornoEvento, Entrada};
use crate::agentes::carga_claude_md;
use crate::almacen::preferencias::leer_conjunto;
use crate::compat_js::{a_cadena_js, es_verdadero_js, longitud_utf16};
use crate::formato::preferencias::render_base_e_indice;
use crate::herramientas::contexto::Base;
use crate::json::{escribir, objeto, Valor};
use crate::rutas::directorio_personal;
use std::path::Path;

// El tope de salida por evento del cliente lo posee `arranque`: pasarse no da error, TRUNCA, y
// unas preferencias cortadas a media frase son peores que no mandarlas.
use super::arranque::TOPE_DE_SALIDA;

/// Puntero para un subagente sin `CLAUDE.md`: dice el PORQUÉ, porque un subagente no sabe que él,
/// a diferencia de la conversación principal, no ha recibido las preferencias.
const PUNTERO_PREFERENCIAS: &str = "## 🎯 Preferencias del usuario — NO están en tu contexto\n\nEste agente arranca SIN los ficheros CLAUDE.md del usuario y del proyecto, así que el\nespejo de preferencias que normalmente entra por ahí NO te ha llegado, y no caben aquí\n(el canal de este evento tiene un tope de tamaño y se truncarían). CÁRGALAS TÚ, antes de\nempezar a trabajar: `get_preferences()` del MCP `engram` (esa vía no está capada). Las reglas\npor tema (un lenguaje, por ejemplo) van en capas aparte: antes de escribir ficheros de un tema, pide\nsu capa con `get_preferences(capa: \"<nombre>\")`; el motor te devuelve sin ejecutar la escritura\nsi no la has cargado TÚ, aunque la sesión principal ya la tenga. Si esa herramienta no figura\nentre las tuyas, hazlo constar en tu informe final.";

/// Cabecera de las preferencias cuando SÍ caben en línea. Dice que no se recarguen por tool: sin
/// esa línea el agente paga dos veces lo mismo.
const CABECERA_EN_LINEA: &str = "## 🎯 Preferencias del usuario\n\nEste agente arranca SIN los ficheros CLAUDE.md del usuario y del proyecto, así que sus\npreferencias viajan COMPLETAS aquí abajo: NO llames a `get_preferences` para cargarlas\n(solo para pedir una capa por tema con `get_preferences(capa: \"<nombre>\")` antes de escribir\nficheros de ese tema: el motor devuelve sin ejecutar la escritura si no la has cargado TÚ).";

/// Petición de cosecha que lleva todo subagente al arrancar. Tres líneas y breve a propósito: es
/// contexto añadido a una tarea que no la pidió y un bloque largo se leería como otra tarea. La
/// cláusula «no llames a `remember`» deja la decisión de guardar en quien encarga, y la de «si no hay
/// nada, no la menciones» impide rellenar el hueco siempre (una cosecha que siempre produce algo no
/// informa).
pub const TEXTO_COSECHA: &str = "🎓 [SUGO Engram: cosecha] Si en esta tarea aprendes algo GENERALIZABLE y con evidencia real (patrón, causa raíz, antipatrón, decisión con su porqué), añade al final de tu informe una sección «## Aprendizajes candidatos», con una línea por aprendizaje: `trigger: … | lesson: … | evidence: …`.\nNo llames tú a `remember`: decide quien te encargó.\nSi no hay nada generalizable, no añadas la sección ni la menciones.";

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
    let mut bloques: Vec<String> = Vec::new();
    // El nombre de la variable es el ya desplegado en las instalaciones: apaga solo la cosecha.
    if e.config.texto("ENGRAM_SUBAGENT_STOP_DISABLE") != Some("1") {
        bloques.push(TEXTO_COSECHA.to_string());
    }
    let usados = longitud_utf16(&bloques.join("\n\n"));
    // Aislado a propósito: un fallo aquí (definición ilegible) no le cuesta al subagente la cosecha.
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
