//! Coste de contexto de Engram a partir del transcript de Claude Code (porte de
//! `src/transcript-cost.js`: `analyzeTranscript` y `formatStatusline`).
//!
//! Responde «¿cuánto contexto consume Engram en esta sesión?», que el panel de uso del cliente
//! no desglosa: los resultados de `recall` y el genoma que inyectan los hooks viajan dentro de
//! «Messages» sin etiquetar. Se casan los `tool_result` con su `tool_use` por id y se suman los
//! de las herramientas de Engram; el genoma inyectado se detecta por su marcador SOLO en las
//! entradas `attachment` de hook (buscarlo en texto libre da falsos positivos: un resultado que
//! lea el CHANGELOG lo menciona).
//!
//! Límites deliberados: mide el ACUMULADO de la sesión (tras una compactación los renders
//! antiguos siguen en el fichero), los tokens son bytes entre 4 y los subagentes se excluyen.
//!
//! FIDELIDAD CON JAVASCRIPT, las trampas que mandan aquí: los tamaños son UNIDADES UTF-16 de la
//! cadena (o del JSON compacto de un bloque), no bytes; `toFixed(1)` redondea los empates
//! exactos hacia arriba; un bloque `null` dentro de `content` hace lanzar a Node y aborta TODO
//! el análisis (no sale línea); el BOM del transcript no se retira.
//!
//! Puerta pública: [`Estadisticas`], [`analizar_transcript`], [`formatear_linea`].

use super::turno::{herramienta_de_engram, HerramientaEngram};
use crate::compat_js::{a_fijo_js, es_verdadero_js, longitud_utf16, redondear_js};
use crate::json::{escribir, leer, numero_a_texto, Objeto, Valor};
use std::collections::HashMap;

/// Prefijos de las herramientas MCP de Engram (el nuevo y el antiguo del rebranding).
const PREFIJOS_ENGRAM: [&str; 2] = ["mcp__engram__", "mcp__miura-recall__"];

/// Marcadores de la cabecera del genoma inyectado por los hooks (nuevo y antiguo).
const MARCADORES_ADN: [&str; 2] = ["ADN DE SUGO ENGRAM", "ADN DE MIURA RECALL"];

/// Heurística bytes por token (≈4 en texto en español o inglés).
const BYTES_POR_TOKEN: f64 = 4.0;

/// Acumulados de la sesión. Los «bytes» son unidades UTF-16 como las que cuenta JavaScript.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Estadisticas {
    /// Llamadas a `recall` cuyo resultado se ha visto.
    pub recall_cuenta: u64,
    /// Tamaño de esos resultados.
    pub recall_bytes: u64,
    /// Resultados de las demás herramientas de Engram.
    pub otras_cuenta: u64,
    /// Tamaño de esos resultados.
    pub otras_bytes: u64,
    /// Inyecciones del genoma por hook.
    pub adn_cuenta: u64,
    /// Tamaño de esas inyecciones.
    pub adn_bytes: u64,
    /// Aproximación de la fila «Messages» del panel: texto, `tool_use` y `tool_result`.
    pub total_mensajes_bytes: u64,
}

/// Tamaño de un valor del transcript (`sizeOf`): cadena, su longitud UTF-16; ausente o `null`,
/// 0; el resto, la longitud UTF-16 de su JSON compacto (que es lo que viaja al modelo).
fn tamano(valor: Option<&Valor>) -> u64 {
    match valor {
        None | Some(Valor::Nulo) => 0,
        Some(Valor::Texto(t)) => longitud_utf16(t) as u64,
        Some(otro) => escribir(otro).map_or(0, |s| longitud_utf16(&s) as u64),
    }
}

/// Clave para casar `tool_use.id` con `tool_result.tool_use_id` como lo haría el `Map` de
/// JavaScript: igualdad de valor para los primitivos (y `undefined` solo con `undefined`) e
/// identidad para listas y objetos, que nunca coinciden entre dos lecturas distintas (`None`).
fn clave_de_id(valor: Option<&Valor>) -> Option<String> {
    match valor {
        None => Some("u".to_string()),
        Some(Valor::Nulo) => Some("n".to_string()),
        Some(Valor::Booleano(b)) => Some(format!("b{b}")),
        Some(Valor::Numero(n)) => Some(format!("d{}", numero_a_texto(*n))),
        Some(Valor::Texto(t)) => Some(format!("s{t}")),
        Some(Valor::Lista(_) | Valor::Objeto(_)) => None,
    }
}

/// Contexto que un hook inyectó de verdad en la conversación (`extractHookContext`): el
/// `additionalContext` si su salida es JSON con esa forma; si no, la salida entera SOLO para
/// `UserPromptSubmit` (el stdout de otros hooks no entra al contexto).
fn contexto_inyectado(adjunto: &Valor) -> String {
    let Some(stdout) = adjunto
        .campo("stdout")
        .and_then(Valor::como_texto)
        .filter(|s| !s.is_empty())
    else {
        return String::new();
    };
    if let Ok(salida) = leer(stdout) {
        let contexto = salida
            .campo("hookSpecificOutput")
            .and_then(|h| h.campo("additionalContext"))
            .and_then(Valor::como_texto);
        if let Some(c) = contexto {
            return c.to_string();
        }
    }
    if adjunto.campo("hookEvent").and_then(Valor::como_texto) == Some("UserPromptSubmit") {
        stdout.to_string()
    } else {
        String::new()
    }
}

/// ¿Es una herramienta MCP de Engram (por prefijo)?
pub(super) fn es_herramienta_de_engram(nombre: &str) -> bool {
    PREFIJOS_ENGRAM.iter().any(|p| nombre.starts_with(p))
}

/// Tipo (`type`) de un bloque, si es texto.
fn tipo_de(bloque: &Valor) -> Option<&str> {
    bloque.campo("type").and_then(Valor::como_texto)
}

/// Analiza un transcript JSONL completo y acumula el coste de contexto de Engram.
///
/// `None` equivale a la excepción de Node: un bloque `null` dentro del `content` de un mensaje
/// de usuario o de asistente aborta el análisis entero. Las líneas ilegibles, laterales o sin
/// mensaje se ignoran en silencio (un transcript a medio escribir no debe romper la línea de
/// estado).
pub fn analizar_transcript(transcript: &str) -> Option<Estadisticas> {
    let mut est = Estadisticas::default();
    // id de `tool_use` -> si es `recall` (true) u otra herramienta de Engram (false).
    let mut herramientas: HashMap<String, bool> = HashMap::new();
    for linea in transcript.split('\n') {
        // Filtro barato antes de parsear: solo mensajes e inyecciones de hooks.
        if linea.is_empty() || (!linea.contains("\"message\"") && !linea.contains("\"attachment\""))
        {
            continue;
        }
        let Ok(evento) = leer(linea) else { continue };
        if evento.campo("isSidechain") == Some(&Valor::Booleano(true)) {
            continue;
        }
        let tipo = evento.campo("type").and_then(Valor::como_texto);

        // Inyecciones de hooks (el genoma y las preferencias): se evalúan ANTES que el mensaje.
        if tipo == Some("attachment") {
            if let Some(adjunto) = evento
                .campo("attachment")
                .filter(|a| tipo_de(a) == Some("hook_success"))
            {
                let inyectado = contexto_inyectado(adjunto);
                if !inyectado.is_empty() {
                    let largo = longitud_utf16(&inyectado) as u64;
                    est.total_mensajes_bytes += largo;
                    if MARCADORES_ADN.iter().any(|m| inyectado.contains(m)) {
                        est.adn_cuenta += 1;
                        est.adn_bytes += largo;
                    }
                }
                continue;
            }
        }

        let Some(mensaje) = evento.campo("message").filter(|m| es_verdadero_js(m)) else {
            continue;
        };
        // Un `content` que no es lista cuenta como un único bloque de texto (`message.content`
        // puede ser una cadena); si falta, es un bloque de texto sin texto (tamaño 0).
        let unico;
        let bloques: &[Valor] = match mensaje.campo("content") {
            Some(Valor::Lista(l)) => l,
            otro => {
                unico = [Valor::Objeto(Objeto::desde_pares(vec![
                    ("type".to_string(), Valor::Texto("text".to_string())),
                    ("text".to_string(), otro.cloned().unwrap_or(Valor::Nulo)),
                ]))];
                &unico
            }
        };
        match tipo {
            Some("assistant") => {
                for bloque in bloques {
                    if bloque.es_nulo() {
                        return None;
                    }
                    match tipo_de(bloque) {
                        Some("tool_use") => {
                            let nombre = bloque.campo("name").and_then(Valor::como_texto);
                            if let Some(nombre) = nombre.filter(|n| es_herramienta_de_engram(n)) {
                                if let Some(clave) = clave_de_id(bloque.campo("id")) {
                                    let es_recall = herramienta_de_engram(nombre)
                                        == Some(HerramientaEngram::Recall);
                                    herramientas.insert(clave, es_recall);
                                }
                            }
                            est.total_mensajes_bytes += tamano(bloque.campo("input"));
                        }
                        Some("text") => est.total_mensajes_bytes += tamano(bloque.campo("text")),
                        _ => {}
                    }
                }
            }
            Some("user") => {
                for bloque in bloques {
                    if bloque.es_nulo() {
                        return None;
                    }
                    match tipo_de(bloque) {
                        Some("tool_result") => {
                            let bytes = tamano(bloque.campo("content"));
                            est.total_mensajes_bytes += bytes;
                            let es_recall = clave_de_id(bloque.campo("tool_use_id"))
                                .and_then(|k| herramientas.get(&k).copied());
                            match es_recall {
                                Some(true) => {
                                    est.recall_cuenta += 1;
                                    est.recall_bytes += bytes;
                                }
                                Some(false) => {
                                    est.otras_cuenta += 1;
                                    est.otras_bytes += bytes;
                                }
                                None => {}
                            }
                        }
                        Some("text") => est.total_mensajes_bytes += tamano(bloque.campo("text")),
                        _ => est.total_mensajes_bytes += tamano(Some(bloque)),
                    }
                }
            }
            _ => {}
        }
    }
    Some(est)
}

/// Tokens estimados de un tamaño en bytes: `Math.round(bytes / 4)`.
pub(super) fn tokens(bytes: u64) -> f64 {
    redondear_js(bytes as f64 / BYTES_POR_TOKEN)
}

/// Notación compacta española de una cifra de tokens (`fmtK`): `980`, `16,4k`, `2k`.
fn formato_k(n: f64) -> String {
    if n < 1000.0 {
        return numero_a_texto(n);
    }
    let k = a_fijo_js(n / 1000.0, 1);
    format!(
        "{}k",
        k.strip_suffix(".0").unwrap_or(&k).replacen('.', ",", 1)
    )
}

/// Compone la línea de la línea de estado: `🧠 SLE 16,4k tok (4,4 % de los mensajes) · 3 recalls
/// · ADN 6,8k`. El porcentaje solo sale si hay mensajes y el bloque ADN solo si hubo inyección.
pub fn formatear_linea(est: &Estadisticas) -> String {
    let total = est.recall_bytes + est.otras_bytes + est.adn_bytes;
    let mut linea = format!("🧠 SLE {} tok", formato_k(tokens(total)));
    if est.total_mensajes_bytes > 0 {
        let pct = a_fijo_js((total as f64 / est.total_mensajes_bytes as f64) * 100.0, 1)
            .replacen('.', ",", 1);
        linea.push_str(&format!(" ({pct} % de los mensajes)"));
    }
    linea.push_str(&format!(
        " · {} recall{}",
        est.recall_cuenta,
        if est.recall_cuenta == 1 { "" } else { "s" }
    ));
    if est.adn_bytes > 0 {
        linea.push_str(&format!(" · ADN {}", formato_k(tokens(est.adn_bytes))));
    }
    linea
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn formato_compacto() {
        assert_eq!(formato_k(980.0), "980");
        assert_eq!(formato_k(1000.0), "1k");
        assert_eq!(formato_k(16400.0), "16,4k");
        assert_eq!(formato_k(1250.0), "1,3k", "el empate exacto sube");
    }

    #[test]
    fn linea_sin_datos_y_con_datos() {
        assert_eq!(
            formatear_linea(&Estadisticas::default()),
            "🧠 SLE 0 tok · 0 recalls"
        );
        let est = Estadisticas {
            recall_cuenta: 1,
            recall_bytes: 8000,
            adn_bytes: 400,
            total_mensajes_bytes: 100_000,
            ..Estadisticas::default()
        };
        assert_eq!(
            formatear_linea(&est),
            "🧠 SLE 2,1k tok (8,4 % de los mensajes) · 1 recall · ADN 100"
        );
    }

    #[test]
    fn casa_resultados_con_su_herramienta() {
        let t = [
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"a","name":"mcp__engram__recall","input":{"q":"x"}}]}}"#,
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"b","name":"mcp__engram__remember","input":{}}]}}"#,
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"a","content":"12345678"},{"type":"tool_result","tool_use_id":"b","content":"12"}]}}"#,
        ]
        .join("\n");
        let est = analizar_transcript(&t).unwrap();
        assert_eq!((est.recall_cuenta, est.recall_bytes), (1, 8));
        assert_eq!((est.otras_cuenta, est.otras_bytes), (1, 2));
        // Las entradas de `tool_use` suman el JSON compacto de su `input` ({"q":"x"} = 9, {} = 2).
        assert_eq!(est.total_mensajes_bytes, 9 + 2 + 8 + 2);
    }

    #[test]
    fn un_bloque_nulo_aborta_todo() {
        let t = r#"{"type":"assistant","message":{"content":[null]}}"#;
        assert_eq!(analizar_transcript(t), None);
        assert!(analizar_transcript("").is_some());
    }

    #[test]
    fn el_genoma_se_detecta_solo_en_adjuntos_de_hook() {
        let adjunto = r#"{"type":"attachment","attachment":{"type":"hook_success","hookEvent":"SessionStart","stdout":"{\"hookSpecificOutput\":{\"additionalContext\":\"ADN DE SUGO ENGRAM x\"}}"}}"#;
        let libre = r#"{"type":"user","message":{"content":"ADN DE SUGO ENGRAM en texto libre"}}"#;
        let est = analizar_transcript(&[adjunto, libre].join("\n")).unwrap();
        assert_eq!(est.adn_cuenta, 1);
        assert_eq!(est.adn_bytes, 20);
    }
}
