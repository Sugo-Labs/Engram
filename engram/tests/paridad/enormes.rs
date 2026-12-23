//! Transcripts de Claude Code construidos a mano y los casos «enormes» de `stop` y `statusline`.
//!
//! Los casos enormes (varios MB) NO se guardan como vectores —pesarían lo mismo en el
//! repositorio—: se construyen aquí y la prueba exige la salida que fija su construcción (ver
//! `paridad_cierre.rs`). Los constructores de líneas (`u`, `a`) los reutiliza también la prueba de
//! la divergencia del corte entre las mitades de un emoji.

use super::Caso;

/// Ruta del transcript dentro del cajón, tal como la ve la entrada de un hook.
const RUTA: &str = "{CAJON}/t.jsonl";

const RECALL: &str = "mcp__engram__recall";

/// Literal JSON de un texto (escapes de `JSON.stringify`). Un fallo de serialización rompe la
/// prueba: con `unwrap_or_default` el transcript saldría con el contenido ausente en silencio.
pub use super::comun::literal_json as js;

/// Línea de transcript de un prompt del usuario con `content` de tipo cadena.
pub fn u(texto: &str) -> String {
    format!(
        "{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":{}}}}}",
        js(texto)
    )
}

/// Línea del asistente con un bloque de texto y una llamada por herramienta dada.
pub fn a(texto: &str, herramientas: &[&str]) -> String {
    let mut b = vec![format!("{{\"type\":\"text\",\"text\":{}}}", js(texto))];
    for h in herramientas {
        b.push(format!(
            "{{\"type\":\"tool_use\",\"name\":{},\"id\":\"x\",\"input\":{{}}}}",
            js(h)
        ));
    }
    format!(
        "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{}]}}}}",
        b.join(",")
    )
}

/// Línea de resultado de herramienta de un transcript.
fn resultado_de(id: &str, contenido: &str) -> String {
    format!(
        "{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":{},\"content\":{}}}]}}}}",
        js(id),
        contenido
    )
}

/// Línea del asistente con una sola llamada de herramienta con id.
fn uso_de(id: &str, nombre: &str, entrada: &str) -> String {
    format!(
        "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":{},\"name\":{},\"input\":{}}}]}}}}",
        js(id),
        js(nombre),
        entrada
    )
}

/// Cierre de turno con un transcript dado en el cajón.
fn con_transcript(nombre: &str, lineas: &[String]) -> Caso {
    Caso::nuevo(
        "stop",
        nombre,
        &format!("{{\"transcript_path\":\"{RUTA}\"}}"),
    )
    .en_cajon("t.jsonl", &lineas.join("\n"))
}

/// Casos «enormes» de `stop`: 24.000 líneas, con y sin señal en el último turno.
pub fn enormes_stop() -> Vec<Caso> {
    let mut lineas = Vec::new();
    for i in 0..12_000 {
        lineas.push(u(&format!(
            "prompt número {i} con bastante texto de relleno para pesar"
        )));
        lineas.push(a(&format!("respuesta {i} {}", "palabra ".repeat(40)), &[]));
    }
    let mut con_senal = lineas.clone();
    con_senal.push(u("último prompt"));
    con_senal.push(a("La causa raíz era un typo en el último turno", &[]));
    let mut con_recall = lineas;
    con_recall.push(u("último"));
    con_recall.push(a("mira", &[RECALL]));
    vec![
        con_transcript("enorme_con_senal", &con_senal),
        con_transcript("enorme_con_recall", &con_recall),
    ]
}

/// Caso «enorme» de la línea de estado: 4.000 recalls con sus resultados.
pub fn enormes_statusline() -> Vec<Caso> {
    let mut lineas = Vec::new();
    for i in 0..4000 {
        lineas.push(uso_de(&format!("r{i}"), RECALL, "{\"query\":\"x\"}"));
        lineas.push(resultado_de(
            &format!("r{i}"),
            &js(&format!("resultado {i} {}", "ñ😀 ".repeat(30))),
        ));
    }
    vec![Caso::nuevo(
        "statusline",
        "enorme",
        &format!("{{\"transcript_path\":\"{RUTA}\"}}"),
    )
    .en_cajon("t.jsonl", &lineas.join("\n"))]
}
