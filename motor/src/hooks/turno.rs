//! Análisis del ÚLTIMO turno de un transcript de Claude Code (porte de `analyzeLastTurn` y su
//! recorrido interno en `src/demand-probe.js`).
//!
//! Un turno empieza con un prompt REAL del usuario (no una inyección de hook, no un resultado
//! de herramienta suelto, no el informe de un subagente) y acumula la prosa de las respuestas del
//! asistente hasta el siguiente. De él interesan cuatro cosas: las señales de lección de la prosa
//! del ASISTENTE, si ya capturó (`remember`), si recuperó memoria (`recall`) y si ya cerró el
//! termómetro (`mark_useful`), y si el usuario se despide.
//!
//! La sonda solo lee lo que el asistente escribe como respuesta: el texto del usuario o de un
//! encargo es recitado (cita reglas y diagnósticos ajenos) y dispararía la captura sin lección
//! nueva. Por eso la entrada de las herramientas (`tool_use`, incluidas las de delegación a
//! subagentes) y los `tool_result` quedan fuera de la prosa, y el prompt del usuario solo se
//! guarda aparte para detectar su despedida.
//!
//! Solo importa el último turno, así que el recorrido guarda UN turno en memoria y no la lista
//! entera: un transcript de decenas de MB no multiplica el consumo. Las líneas corruptas o
//! incompletas (un fichero a medio escribir) se saltan sin más.
//!
//! Los nombres de herramienta dependen del nombre del servidor MCP (`mcp__engram__*` y el
//! antiguo `mcp__miura-recall__*`): con otro nombre el turno no cuenta como capturado.
//!
//! Puerta pública: [`Turno`], [`recorrer_turnos`], [`UltimoTurno`], [`analizar_ultimo_turno`],
//! [`herramienta_de_engram`].

use super::sonda::{
    detectar_cierre, detectar_senales, extracto_alrededor, Senales, RADIO_EXTRACTO,
};
use crate::json::{leer, Valor};

/// Qué herramienta de Engram es una herramienta de un transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HerramientaEngram {
    /// `remember`: captura una lección.
    Remember,
    /// `recall`: recupera memoria (materia para el termómetro).
    Recall,
    /// `mark_useful`: cierra el termómetro.
    MarkUseful,
}

/// Clasifica un nombre de herramienta MCP (con el prefijo nuevo y el antiguo del rebranding).
pub fn herramienta_de_engram(nombre: &str) -> Option<HerramientaEngram> {
    match nombre {
        "mcp__engram__remember" | "mcp__miura-recall__remember" => {
            Some(HerramientaEngram::Remember)
        }
        "mcp__engram__recall" | "mcp__miura-recall__recall" => Some(HerramientaEngram::Recall),
        "mcp__engram__mark_useful" | "mcp__miura-recall__mark_useful" => {
            Some(HerramientaEngram::MarkUseful)
        }
        _ => None,
    }
}

/// Lo que el cierre necesita saber del último turno.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UltimoTurno {
    /// Señales de lección de la prosa del turno.
    pub senales: Senales,
    /// Fragmento alrededor de la primera señal (`""` si no hay ninguna).
    pub extracto: String,
    /// Posición del turno en el transcript (0 el primero): identifica la evaluación ya hecha, porque
    /// las señales de un turno estéril son las mismas en todos.
    pub ordinal: usize,
    /// El asistente llamó a `remember` en el turno.
    pub tiene_remember: bool,
    /// El asistente llamó a `recall` en el turno.
    pub tiene_recall: bool,
    /// El asistente llamó a `mark_useful` en el turno.
    pub tiene_mark_useful: bool,
    /// El prompt del usuario se despide.
    pub tiene_cierre_sesion: bool,
}

/// Un turno del transcript: prosa y herramientas de Engram usadas. Lo producen los recorridos
/// ([`recorrer_turnos`]) y lo consumen el cierre (último turno) y la sonda de demanda (todos).
pub struct Turno {
    /// Prosa de las respuestas del asistente, unida por saltos de línea (sin el prompt del usuario).
    pub prosa: String,
    /// Prosa del prompt del usuario: la despedida se busca aquí, nunca las señales de lección.
    pub prosa_usuario: String,
    /// Llamadas a `remember` del turno (la sonda de demanda cuenta cada una).
    pub remembers: u32,
    /// El asistente llamó a `recall`.
    pub recall: bool,
    /// El asistente llamó a `mark_useful`.
    pub mark_useful: bool,
}

/// Texto de los bloques `text` de un `message.content` (cadena o lista de bloques). Los
/// `tool_result`, `thinking` y demás bloques que no son prosa quedan fuera.
fn prosa_de(contenido: Option<&Valor>) -> String {
    match contenido {
        Some(Valor::Texto(t)) => t.clone(),
        Some(Valor::Lista(bloques)) => bloques
            .iter()
            .filter(|b| b.campo("type").and_then(Valor::como_texto) == Some("text"))
            .filter_map(|b| b.campo("text").and_then(Valor::como_texto))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// Origen de las líneas `user` que Claude Code escribe cuando termina una tarea en segundo plano:
/// no es el usuario sino el informe de un subagente.
const ORIGEN_INFORME_DE_SUBAGENTE: &str = "task-notification";

/// ¿Es el evento `user` un prompt real que abre turno? No lo es si lo inyectó un hook
/// (`isMeta`), si es el informe de un subagente ni si solo trae `tool_result` (fontanería, no un
/// turno).
///
/// El informe de un subagente llega como línea `user`; si abriese turno, el «último turno» pasaría
/// a ser ese informe y el cierre evaluaría otra vez la misma conversación como si fuese nueva.
fn es_prompt_real(evento: &Valor, contenido: Option<&Valor>) -> bool {
    if evento.campo("isMeta") == Some(&Valor::Booleano(true)) {
        return false;
    }
    let origen = evento
        .campo("origin")
        .and_then(|o| o.campo("kind"))
        .and_then(Valor::como_texto);
    if origen == Some(ORIGEN_INFORME_DE_SUBAGENTE) {
        return false;
    }
    match contenido {
        Some(Valor::Texto(t)) => !t.is_empty(),
        Some(Valor::Lista(bloques)) => bloques
            .iter()
            .any(|b| b.campo("type").and_then(Valor::como_texto) == Some("text")),
        _ => false,
    }
}

/// Recorre un transcript JSONL (texto íntegro) entregando cada turno cuando se CIERRA (al abrirse
/// el siguiente o al acabar el texto), en orden. Un único recorrido para el cierre y para la sonda
/// de demanda: la definición de «turno» (prompt real, sin sidechains ni inyecciones de hook) tiene
/// un solo dueño y no puede divergir entre la vara del recordatorio y la del gate.
///
/// Por qué un callback y no una lista: el cierre solo necesita el último turno y un transcript de
/// decenas de MB no debe multiplicar su consumo; la sonda acumula lo que quiera por su cuenta.
pub fn recorrer_turnos(transcript: &str, mut cerrado: impl FnMut(Turno)) {
    let mut actual: Option<Turno> = None;
    for linea in transcript.split('\n') {
        // Filtro barato antes de parsear: todo evento con mensaje lleva esa clave.
        if linea.is_empty() || !linea.contains("\"message\"") {
            continue;
        }
        let Ok(evento) = leer(linea) else { continue };
        if evento.campo("isSidechain") == Some(&Valor::Booleano(true)) {
            continue;
        }
        let contenido = evento.campo("message").and_then(|m| m.campo("content"));
        match evento.campo("type").and_then(Valor::como_texto) {
            Some("user") => {
                if es_prompt_real(&evento, contenido) {
                    let nuevo = Turno {
                        prosa: String::new(),
                        prosa_usuario: prosa_de(contenido),
                        remembers: 0,
                        recall: false,
                        mark_useful: false,
                    };
                    if let Some(previo) = actual.replace(nuevo) {
                        cerrado(previo);
                    }
                }
            }
            Some("assistant") => {
                let Some(turno) = actual.as_mut() else {
                    continue;
                };
                let prosa = prosa_de(contenido);
                if !prosa.is_empty() {
                    if !turno.prosa.is_empty() {
                        turno.prosa.push('\n');
                    }
                    turno.prosa.push_str(&prosa);
                }
                for bloque in contenido.and_then(Valor::como_lista).unwrap_or_default() {
                    if bloque.campo("type").and_then(Valor::como_texto) != Some("tool_use") {
                        continue;
                    }
                    match bloque
                        .campo("name")
                        .and_then(Valor::como_texto)
                        .and_then(herramienta_de_engram)
                    {
                        Some(HerramientaEngram::Remember) => turno.remembers += 1,
                        Some(HerramientaEngram::Recall) => turno.recall = true,
                        Some(HerramientaEngram::MarkUseful) => turno.mark_useful = true,
                        None => {}
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(ultimo) = actual {
        cerrado(ultimo);
    }
}

/// Analiza el último turno de un transcript JSONL (texto íntegro). `None` si no hay turnos.
pub fn analizar_ultimo_turno(transcript: &str) -> Option<UltimoTurno> {
    let mut ultimo: Option<Turno> = None;
    let mut cerrados = 0usize;
    recorrer_turnos(transcript, |t| {
        ultimo = Some(t);
        cerrados += 1;
    });
    let turno = ultimo?;
    let senales = detectar_senales(&turno.prosa);
    let extracto = senales.primer_indice.map_or_else(String::new, |i| {
        extracto_alrededor(&turno.prosa, i, RADIO_EXTRACTO)
    });
    Some(UltimoTurno {
        extracto,
        ordinal: cerrados - 1,
        senales,
        tiene_remember: turno.remembers > 0,
        tiene_recall: turno.recall,
        tiene_mark_useful: turno.mark_useful,
        tiene_cierre_sesion: detectar_cierre(&turno.prosa_usuario),
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn usuario(t: &str) -> String {
        format!("{{\"type\":\"user\",\"message\":{{\"role\":\"user\",\"content\":{t:?}}}}}")
    }

    fn asistente(t: &str, herramientas: &[&str]) -> String {
        let usos: String = herramientas
            .iter()
            .map(|n| {
                format!(",{{\"type\":\"tool_use\",\"name\":\"{n}\",\"id\":\"x\",\"input\":{{}}}}")
            })
            .collect();
        format!(
            "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":{t:?}}}{usos}]}}}}"
        )
    }

    #[test]
    fn sin_turnos_no_hay_analisis() {
        assert_eq!(analizar_ultimo_turno(""), None);
        assert_eq!(analizar_ultimo_turno("no json\n{\"a\":1}"), None);
        // Un asistente suelto, sin prompt previo, no abre turno.
        assert_eq!(analizar_ultimo_turno(&asistente("hola", &[])), None);
    }

    #[test]
    fn clasifica_el_ultimo_turno() {
        let t = [
            usuario("busca algo"),
            asistente("Voy a mirar", &["mcp__engram__recall"]),
            usuario("vale, hasta mañana"),
            asistente(
                "La causa raíz era un typo",
                &["mcp__miura-recall__mark_useful"],
            ),
        ]
        .join("\n");
        let r = analizar_ultimo_turno(&t).unwrap();
        assert!(!r.tiene_recall, "el recall era del turno anterior");
        assert!(r.tiene_mark_useful && !r.tiene_remember);
        assert!(r.tiene_cierre_sesion);
        assert_eq!(r.senales.puntuacion, 2);
        assert!(r.extracto.contains("causa raíz"));
    }

    #[test]
    fn ignora_metas_sidechains_y_resultados() {
        let meta = "{\"type\":\"user\",\"isMeta\":true,\"message\":{\"content\":\"hook\"}}";
        let lateral = "{\"type\":\"user\",\"isSidechain\":true,\"message\":{\"content\":\"sub\"}}";
        let resultado = "{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"content\":\"x\"}]}}";
        let t = [
            usuario("hola"),
            meta.into(),
            lateral.into(),
            resultado.into(),
        ]
        .join("\n");
        let r = analizar_ultimo_turno(&t).unwrap();
        assert_eq!(r.senales.puntuacion, 0);
        assert!(!r.tiene_cierre_sesion);
    }

    #[test]
    fn la_sonda_no_lee_la_entrada_de_las_herramientas_de_delegacion() {
        let encargo = "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"Lanzo el subagente\"},{\"type\":\"tool_use\",\"name\":\"Agent\",\"id\":\"x\",\"input\":{\"prompt\":\"Busca la causa raíz y el antipatrón\"}}]}}";
        let t = [usuario("hola"), encargo.into()].join("\n");
        let r = analizar_ultimo_turno(&t).unwrap();
        assert_eq!(r.senales.puntuacion, 0);
        assert_eq!(r.extracto, "");
    }

    #[test]
    fn la_sonda_no_lee_el_texto_del_usuario() {
        let t = [
            usuario("la causa raíz era un typo, el antipatrón de siempre"),
            asistente("Entendido", &[]),
        ]
        .join("\n");
        let r = analizar_ultimo_turno(&t).unwrap();
        assert_eq!(r.senales.puntuacion, 0);
        // La despedida sí se busca en el texto del usuario.
        let t = [usuario("hasta mañana"), asistente("Hasta luego", &[])].join("\n");
        assert!(analizar_ultimo_turno(&t).unwrap().tiene_cierre_sesion);
    }

    #[test]
    fn el_informe_de_un_subagente_no_abre_turno() {
        let informe = "{\"type\":\"user\",\"origin\":{\"kind\":\"task-notification\"},\"message\":{\"content\":\"<task-notification>fin</task-notification>\"}}";
        let base = [usuario("hola"), asistente("La causa raíz era un typo", &[])];
        let sin = analizar_ultimo_turno(&base.join("\n")).unwrap();
        let con = analizar_ultimo_turno(
            &[base.as_slice(), &[informe.to_string()]]
                .concat()
                .join("\n"),
        )
        .unwrap();
        assert_eq!(con, sin, "el informe no cambia el último turno");
        assert_eq!(con.ordinal, 0);
    }

    #[test]
    fn herramientas_de_engram() {
        assert_eq!(
            herramienta_de_engram("mcp__engram__remember"),
            Some(HerramientaEngram::Remember)
        );
        assert_eq!(herramienta_de_engram("mcp__otro__remember"), None);
    }
}
