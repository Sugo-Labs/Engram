//! Lo que el usuario escribió en una línea `user` de un transcript de Claude Code.
//!
//! El cliente mete en esas líneas mucho que el usuario no ha escrito: resúmenes de compactación,
//! contexto del editor, la salida de las órdenes locales, texto ajeno pegado. Si contase como
//! suyo, una frase citada ahí dispararía una corrección o una despedida que nadie ha dicho.
//!
//! También manda turnos enteros que el usuario no ha escrito (el informe de un subagente, el mensaje
//! de otra sesión, el aviso de una tarea en segundo plano), y el evento del hook de turno no dice de
//! quién son: se reconocen por cómo empiezan ([`lo_escribe_el_cliente`]).
//!
//! Puerta pública (de la biblioteca): [`palabras_del_usuario`], [`lo_escribe_el_cliente`].

use super::turno::bloques_de_texto;
use crate::json::Valor;

/// Etiquetas cuyo tramo entero (apertura, contenido y cierre) inyecta el cliente. El cierre repite
/// los atributos de la apertura (`<pasted_content id="…">…</pasted_content id="…">`).
const ETIQUETAS_INYECTADAS: [&str; 8] = [
    "system-reminder",
    "ide_opened_file",
    "ide_selection",
    "browser_instruction",
    "command-name",
    "command-message",
    "local-command-stdout",
    "pasted_content",
];

/// Envoltorio de los argumentos de una orden de barra: la etiqueta es del cliente, pero lo que
/// lleva dentro lo ha tecleado el usuario.
const ENVOLTORIO_DE_ARGUMENTOS: [&str; 2] = ["<command-args>", "</command-args>"];

/// Comienzo del bloque que el cliente escribe cuando el usuario corta una respuesta.
const AVISO_DE_INTERRUPCION: &str = "[Request interrupted by user";

/// Línea con la que el cliente presenta el mensaje de otro agente o de otra sesión; sigue hasta el
/// salto de línea con variantes («while you were working»).
const PRESENTACION_DE_OTRA_SESION: &str = "Another Claude session sent a message";

/// Cómo empieza, tras la presentación si la hay, un turno que manda el cliente.
const APERTURAS_DEL_CLIENTE: [&str; 4] = [
    "<task-notification>",
    "<agent-message ",
    "<cross-session-message ",
    // Antigravity, al devolver el turno a quien lanzó algo.
    "The following is a <SYSTEM_MESSAGE>",
];

/// ¿El `prompt` de un turno lo escribe el cliente y no el usuario? Solo cuenta el comienzo: un
/// mensaje del usuario que cita uno de estos más adelante sigue siendo suyo.
///
/// Las tareas programadas del cliente llegan con el texto que se programó, sin nada que las distinga.
pub(crate) fn lo_escribe_el_cliente(prompt: &str) -> bool {
    let texto = prompt.trim_start();
    let cuerpo = match texto.strip_prefix(PRESENTACION_DE_OTRA_SESION) {
        Some(resto) => resto
            .split_once('\n')
            .map_or("", |(_, cuerpo)| cuerpo.trim_start()),
        None => texto,
    };
    APERTURAS_DEL_CLIENTE
        .iter()
        .any(|apertura| cuerpo.starts_with(apertura))
}

/// Texto propio del usuario en el `message.content` de un evento `user`, con sus bloques unidos por
/// saltos de línea; vacío si no escribió nada (un resumen de compactación, por ejemplo).
pub(super) fn palabras_del_usuario(evento: &Valor, contenido: Option<&Valor>) -> String {
    if evento.campo("isCompactSummary") == Some(&Valor::Booleano(true)) {
        return String::new();
    }
    bloques_de_texto(contenido)
        .into_iter()
        .filter(|bloque| !bloque.starts_with(AVISO_DE_INTERRUPCION))
        .map(sin_inyecciones)
        .filter(|bloque| !bloque.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Un bloque de texto sin los tramos de [`ETIQUETAS_INYECTADAS`]. Una apertura sin su cierre se
/// queda: es el usuario nombrando la etiqueta.
fn sin_inyecciones(bloque: &str) -> String {
    let mut limpio = String::with_capacity(bloque.len());
    let mut resto = bloque;
    while let Some(posicion) = resto.find('<') {
        let (antes, desde) = resto.split_at(posicion);
        limpio.push_str(antes);
        if let Some(largo) = largo_del_tramo(desde) {
            resto = &desde[largo..];
        } else {
            limpio.push('<');
            resto = &desde[1..];
        }
    }
    limpio.push_str(resto);
    for marca in ENVOLTORIO_DE_ARGUMENTOS {
        limpio = limpio.replace(marca, "");
    }
    limpio
}

/// Bytes del tramo inyectado que empieza en `desde` (un `<`), o `None` si ahí no hay ninguno.
fn largo_del_tramo(desde: &str) -> Option<usize> {
    let tras_el_menor = &desde[1..];
    ETIQUETAS_INYECTADAS.iter().find_map(|nombre| {
        let tras_el_nombre = tras_el_menor.strip_prefix(nombre)?;
        if !tras_el_nombre.starts_with(['>', ' ']) {
            return None;
        }
        let atributos = &tras_el_nombre[..tras_el_nombre.find('>')?];
        let cierre = format!("</{nombre}{atributos}>");
        Some(desde.find(&cierre)? + cierre.len())
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    fn dicho(linea: &str) -> String {
        let evento = leer(linea).unwrap();
        let contenido = evento.campo("message").and_then(|m| m.campo("content"));
        palabras_del_usuario(&evento, contenido)
    }

    fn texto(t: &str) -> String {
        dicho(&format!("{{\"message\":{{\"content\":{t:?}}}}}"))
    }

    #[test]
    fn el_texto_sin_inyecciones_queda_igual() {
        for t in [
            "no era eso, el precio va sin IVA",
            "a < b y <b>negrita</b>",
            "la etiqueta <ide_selection> sin cierre se queda",
            "<system-reminders>no es la etiqueta</system-reminders>",
        ] {
            assert_eq!(texto(t), t);
        }
    }

    #[test]
    fn los_tramos_inyectados_salen_y_lo_demas_queda() {
        for etiqueta in ETIQUETAS_INYECTADAS {
            let t = format!("antes <{etiqueta}>nunca más</{etiqueta}> después");
            assert_eq!(texto(&t), "antes  después", "{etiqueta}");
        }
        let pegado =
            "mira <pasted_content id=\"a1\">\nno era eso </pasted_content>\n</pasted_content id=\"a1\"> ya";
        assert_eq!(texto(pegado), "mira  ya");
    }

    #[test]
    fn los_argumentos_de_una_orden_son_del_usuario() {
        let orden = "<command-message>loop</command-message>\n<command-name>/loop</command-name>\n<command-args>hasta mañana</command-args>";
        assert_eq!(texto(orden).trim(), "hasta mañana");
    }

    #[test]
    fn los_turnos_del_cliente_se_reconocen_por_su_comienzo() {
        for t in [
            "<task-notification>\n<task-id>a1</task-id>\n</task-notification>",
            "Another Claude session sent a message:\n<agent-message from=\"b2\">informe</agent-message>\n\nnota",
            "Another Claude session sent a message while you were working:\n<cross-session-message from=\"c3\">hola</cross-session-message>",
            "\n <agent-message from=\"b2\">sin presentación</agent-message>",
            "The following is a <SYSTEM_MESSAGE> not actually sent by the user.",
        ] {
            assert!(lo_escribe_el_cliente(t), "{t}");
        }
    }

    #[test]
    fn un_mensaje_del_usuario_que_cita_uno_del_cliente_es_del_usuario() {
        for t in [
            "¿qué significa <task-notification>?",
            "me ha llegado esto:\n<agent-message from=\"b2\">informe</agent-message>",
            "Another Claude session sent a message: ¿qué hago con eso?",
            "Another Claude session sent a message\n¿y ahora <task-notification>?",
            "<task-notifications>no es la etiqueta",
            "",
        ] {
            assert!(!lo_escribe_el_cliente(t), "{t}");
        }
    }

    #[test]
    fn bloques_del_editor_interrupciones_y_compactaciones_no_son_del_usuario() {
        let bloques = "{\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"<ide_opened_file>a.rs</ide_opened_file>\"},{\"type\":\"text\",\"text\":\"[Request interrupted by user]\"},{\"type\":\"text\",\"text\":\"sigue\"}]}}";
        assert_eq!(dicho(bloques), "sigue");
        let resumen = "{\"isCompactSummary\":true,\"message\":{\"content\":\"el usuario dijo hasta mañana\"}}";
        assert_eq!(dicho(resumen), "");
    }
}
