//! Análisis del ÚLTIMO turno de un transcript de Claude Code (porte de `analyzeLastTurn` y su
//! recorrido interno en `src/demand-probe.js`).
//!
//! Un turno empieza con un prompt REAL del usuario (no una inyección de hook, no un resultado
//! de herramienta suelto, no el informe de un subagente) y acumula la prosa de las respuestas del
//! asistente hasta el siguiente. De él interesan cuatro cosas: las señales de lección (cada una
//! en el mensaje del usuario o en la prosa del asistente, según su fuente), si ya capturó
//! (`remember`), si recuperó memoria (`recall`) y si ya cerró el termómetro (`mark_useful`), y
//! si el usuario se despide.
//!
//! Los dos textos se guardan aparte. La entrada de las herramientas (`tool_use`, incluidas las de
//! delegación a subagentes) y los `tool_result` quedan fuera de ambos, y del mensaje del usuario
//! sale además lo que el cliente le inyecta (`palabras_usuario`).
//!
//! Solo importa el último turno, así que el recorrido guarda UN turno en memoria y no la lista
//! entera: un transcript de decenas de MB no multiplica el consumo. Las líneas corruptas o
//! incompletas (un fichero a medio escribir) se saltan sin más.
//!
//! Los nombres de herramienta dependen del nombre del servidor MCP (`mcp__engram__*` y el
//! antiguo `mcp__miura-recall__*`): con otro nombre el turno no cuenta como capturado.
//!
//! Qué hizo el asistente con las herramientas del turno (commits, cambios, pendientes tocados) lo
//! interpreta [`super::obra`]; aquí solo se le entregan los bloques de cada turno.
//!
//! Puerta pública: [`Turno`], [`recorrer_turnos`], [`UltimoTurno`], [`analizar_ultimo_turno`],
//! [`herramienta_de_engram`].

use super::obra::Obra;
use super::palabras_usuario::palabras_del_usuario;
use super::sonda::{
    detectar_cierre, detectar_senales, extracto_alrededor, Fuente, Senales, RADIO_EXTRACTO,
};
use crate::compat_js::ms_desde_iso;
use crate::json::{leer, Valor};
use crate::pendientes::avisos::{ids_nombrados, TurnoAcabado};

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
    /// Señales de lección del turno.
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
    /// El mensaje del usuario se despide.
    pub tiene_cierre_sesion: bool,
    /// Lo que se hizo y se dijo en él, para los pendientes.
    pub acabado: TurnoAcabado,
}

/// Un turno del transcript: prosa y herramientas de Engram usadas. Lo producen los recorridos
/// ([`recorrer_turnos`]) y lo consumen el cierre (último turno) y la sonda de demanda (todos).
pub struct Turno {
    /// Prosa de las respuestas del asistente, unida por saltos de línea (sin el prompt del usuario).
    pub prosa: String,
    /// Lo que el usuario escribió, sin lo inyectado por el cliente: aquí se buscan la despedida y
    /// las señales que pronuncia él.
    pub prosa_usuario: String,
    /// Llamadas a `remember` del turno (la sonda de demanda cuenta cada una).
    pub remembers: u32,
    /// El asistente llamó a `recall`.
    pub recall: bool,
    /// El asistente llamó a `mark_useful`.
    pub mark_useful: bool,
    /// Lo que hizo con las demás herramientas.
    pub obra: Obra,
    /// Cuándo escribió el usuario (ms epoch), si la línea lo dice.
    pub empezo: Option<i64>,
}

impl Turno {
    /// Señales del turno y extracto de `radio` unidades UTF-16 alrededor de la primera (`""` si no
    /// hay ninguna), tomado del texto en el que está.
    pub fn senales_y_extracto(&self, radio: usize) -> (Senales, String) {
        let senales = detectar_senales(&self.prosa_usuario, &self.prosa);
        let extracto = senales
            .primera
            .map_or_else(String::new, |(fuente, indice)| {
                let texto = match fuente {
                    Fuente::Usuario => &self.prosa_usuario,
                    Fuente::Asistente => &self.prosa,
                };
                extracto_alrededor(texto, indice, radio)
            });
        (senales, extracto)
    }
}

/// Bloques de texto de un `message.content` (cadena o lista de bloques). Los `tool_result`,
/// `thinking` y demás bloques que no son prosa quedan fuera.
pub(super) fn bloques_de_texto(contenido: Option<&Valor>) -> Vec<&str> {
    match contenido {
        Some(Valor::Texto(t)) => vec![t],
        Some(Valor::Lista(bloques)) => bloques
            .iter()
            .filter(|b| b.campo("type").and_then(Valor::como_texto) == Some("text"))
            .filter_map(|b| b.campo("text").and_then(Valor::como_texto))
            .collect(),
        _ => Vec::new(),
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
                        prosa_usuario: palabras_del_usuario(&evento, contenido),
                        remembers: 0,
                        recall: false,
                        mark_useful: false,
                        obra: Obra::default(),
                        empezo: evento
                            .campo("timestamp")
                            .and_then(Valor::como_texto)
                            .and_then(ms_desde_iso),
                    };
                    if let Some(previo) = actual.replace(nuevo) {
                        cerrado(previo);
                    }
                } else if let Some(turno) = actual.as_mut() {
                    turno.obra.anotar_resultados(contenido);
                }
            }
            Some("assistant") => {
                let Some(turno) = actual.as_mut() else {
                    continue;
                };
                let prosa = bloques_de_texto(contenido).join("\n");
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
                    turno.obra.anotar_uso(bloque);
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
    let (senales, extracto) = turno.senales_y_extracto(RADIO_EXTRACTO);
    Some(UltimoTurno {
        extracto,
        ordinal: cerrados - 1,
        senales,
        tiene_remember: turno.remembers > 0,
        tiene_recall: turno.recall,
        tiene_mark_useful: turno.mark_useful,
        tiene_cierre_sesion: detectar_cierre(&turno.prosa_usuario),
        acabado: TurnoAcabado {
            nombrados: ids_nombrados(&turno.prosa),
            commits: turno.obra.commits(),
            hizo_algo: turno.obra.hizo_algo,
            tocados: turno.obra.pendientes_tocados,
            empezo: turno.empezo,
            final_de_la_prosa: turno.prosa,
        },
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

    fn analizado(dicho: &str, respondido: &str) -> UltimoTurno {
        analizar_ultimo_turno(&[usuario(dicho), asistente(respondido, &[])].join("\n")).unwrap()
    }

    #[test]
    fn la_correccion_la_dice_el_usuario_y_no_el_asistente() {
        let frase = "no era eso, el precio va sin IVA";
        let r = analizado(frase, "Entendido");
        assert_eq!(r.senales.etiquetas, vec!["corrección-usuario"]);
        assert_eq!(r.extracto, frase);
        let r = analizado("revisa el precio", frase);
        assert_eq!(r.senales.puntuacion, 0);
    }

    #[test]
    fn el_diagnostico_en_boca_del_usuario_no_es_leccion() {
        let r = analizado(
            "la causa raíz era un typo, el antipatrón de siempre",
            "Entendido",
        );
        assert_eq!(r.senales.puntuacion, 0);
        // La despedida sí se busca en el texto del usuario.
        assert!(analizado("hasta mañana", "Hasta luego").tiene_cierre_sesion);
    }

    #[test]
    fn el_extracto_sale_del_texto_en_el_que_esta_la_primera_senal() {
        let relleno = "palabra ".repeat(40);
        let respuesta = format!("{relleno}la causa raíz era el redondeo");
        let r = analizado("no vuelvas a redondear", &respuesta);
        assert_eq!(r.extracto, "no vuelvas a redondear");
        let r = analizado("revisa el redondeo", &respuesta);
        assert!(
            r.extracto.ends_with("la causa raíz era el redondeo"),
            "{}",
            r.extracto
        );
    }

    #[test]
    fn lo_que_inyecta_el_cliente_no_cuenta_como_dicho_por_el_usuario() {
        let resumen = "{\"type\":\"user\",\"isCompactSummary\":true,\"message\":{\"content\":\"Resumen: el usuario dijo no era eso y hasta mañana\"}}";
        let t = [
            resumen.to_string(),
            asistente("La causa raíz era un typo", &[]),
        ]
        .join("\n");
        let r = analizar_ultimo_turno(&t).unwrap();
        assert_eq!(r.senales.etiquetas, vec!["causa-raíz"]);
        assert!(!r.tiene_cierre_sesion);
        assert!(r.extracto.starts_with("La causa raíz"), "{}", r.extracto);
        let r = analizado(
            "<system-reminder>nunca más; hasta mañana</system-reminder>sigue",
            "Vale",
        );
        assert_eq!(r.senales.puntuacion, 0);
        assert!(!r.tiene_cierre_sesion);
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
    fn el_ultimo_turno_trae_lo_hecho_y_lo_dicho_para_los_pendientes() {
        let hecho = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Cierro el #12."},{"type":"tool_use","name":"Bash","id":"c1","input":{"command":"git commit -m \"Arregla el redondeo\""}},{"type":"tool_use","name":"Bash","id":"c2","input":{"command":"git commit -m \"No llega a guardarse\""}},{"type":"tool_use","name":"mcp__engram__pending","id":"p","input":{"accion":"done","id":7}}]}}"#;
        let salida = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"c1","content":"ok"},{"type":"tool_result","tool_use_id":"c2","is_error":true,"content":"nada que guardar"}]}}"#;
        let t = [
            usuario("mira el #99"),
            asistente("Hablo del #98", &["Edit"]),
            usuario("sigue"),
            hecho.into(),
            salida.into(),
        ]
        .join("\n");
        let a = analizar_ultimo_turno(&t).unwrap().acabado;
        let ids: Vec<i64> = a.nombrados.iter().map(|i| i.valor()).collect();
        assert_eq!(ids, [12], "ni los del usuario ni los de otro turno");
        assert_eq!(a.commits, ["Arregla el redondeo"]);
        assert!(a.hizo_algo);
        assert_eq!(a.tocados.len(), 1);
        assert!(a.final_de_la_prosa.contains("Cierro el #12"));

        let solo_lee = [usuario("mira"), asistente("Leo", &["Read"])].join("\n");
        assert!(!analizar_ultimo_turno(&solo_lee).unwrap().acabado.hizo_algo);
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
