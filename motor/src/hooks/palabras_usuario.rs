//! Lo que el usuario escribió en una línea `user` de un transcript de Claude Code.
//!
//! El cliente mete en esas líneas mucho que el usuario no ha escrito: resúmenes de compactación,
//! contexto del editor, la salida de las órdenes locales, texto ajeno pegado. Si contase como
//! suyo, una frase citada ahí dispararía una corrección o una despedida que nadie ha dicho.
//!
//! Puerta pública: [`palabras_del_usuario`].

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
    fn bloques_del_editor_interrupciones_y_compactaciones_no_son_del_usuario() {
        let bloques = "{\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"<ide_opened_file>a.rs</ide_opened_file>\"},{\"type\":\"text\",\"text\":\"[Request interrupted by user]\"},{\"type\":\"text\",\"text\":\"sigue\"}]}}";
        assert_eq!(dicho(bloques), "sigue");
        let resumen = "{\"isCompactSummary\":true,\"message\":{\"content\":\"el usuario dijo hasta mañana\"}}";
        assert_eq!(dicho(resumen), "");
    }
}
