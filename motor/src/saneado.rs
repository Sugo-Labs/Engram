//! Dueño de cómo se neutraliza un texto ajeno antes de enseñarlo (al agente o a un terminal).
//!
//! Por qué (rust.md B.9, auditoría 09/12, M5-02): el corpus guarda texto que escribe un LLM
//! (`remember`) o que llega de ficheros importados y de nodos remotos de la Colmena. Impreso tal
//! cual, un ESC inyecta secuencias ANSI (reescribir pantalla, título de ventana, OSC 52 de
//! portapapeles) y un salto de línea fabrica una línea con aspecto de otro origen. Había dos
//! políticas (la de la sección de recall de la Colmena y ninguna en las órdenes de consola); vive
//! aquí una vez y todas las salidas la piden.
//!
//! Dos políticas: lo del corpus propio solo se neutraliza para el terminal (`para_terminal`); lo de
//! otro nodo se depura además de todo lo que no se ve (`sanear_*`).
//!
//! Puerta pública: [`sanear_texto`], [`sanear_multilinea`], [`sanear_origen`], [`parece_vacio`],
//! [`TOPE_ORIGEN`], [`para_terminal`], [`para_terminal_multilinea`].

/// Un carácter neutralizado: los de control (C0 con ESC, DEL y C1) y los separadores U+2028 y
/// U+2029 (saltos de línea para otros renderizadores aunque no sean de control) pasan a espacio.
/// Con `conservar_saltos` se respetan `\n` y `\t`, para el texto que de verdad es multilínea.
fn neutralizar(c: char, conservar_saltos: bool) -> char {
    if conservar_saltos && (c == '\n' || c == '\t') {
        return c;
    }
    if c.is_control() || c == '\u{2028}' || c == '\u{2029}' {
        ' '
    } else {
        c
    }
}

/// Tope de un nombre de origen (dueño, par): lo que cabe en una línea sin tapar el contenido.
pub const TOPE_ORIGEN: usize = 64;

/// Los unidores de ancho cero que SÍ hacen falta: componen emojis y separan letras en persa y en
/// varias escrituras de la India.
fn es_unidor(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}')
}

/// El selector que pide la forma de emoji.
const FORMA_DE_EMOJI: char = '\u{fe0f}';

/// Caracteres que no se ven y con los que se esconde texto a quien lee (o se le da la vuelta) sin
/// que el modelo deje de leerlo: ancho cero, cambios de dirección, BOM, guion blando, selectores de
/// variación, etiquetas y los demás «ignorables» de Unicode. Los unidores y [`FORMA_DE_EMOJI`] no
/// están: los juzga [`depurar`] por su contexto.
fn es_invisible(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}' | '\u{17b4}'..='\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}' | '\u{200e}'..='\u{200f}'
        | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}'
        | '\u{fe00}'..='\u{fe0e}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}'
        | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// El texto ajeno sin nada invisible ni de control. Un control pasa a espacio (así no pega dos
/// palabras) y un invisible desaparece. De los unidores seguidos queda uno y [`FORMA_DE_EMOJI`] solo
/// se conserva tras un carácter visible: en ristra servirían para esconder datos.
fn depurar(texto: &str, conservar_saltos: bool) -> impl Iterator<Item = char> + '_ {
    let mut previo: Option<char> = None;
    texto.chars().filter_map(move |c| {
        let sale = if es_unidor(c) {
            !previo.is_some_and(es_unidor)
        } else if c == FORMA_DE_EMOJI {
            previo.is_some_and(|p| !p.is_whitespace() && !es_unidor(p) && p != FORMA_DE_EMOJI)
        } else {
            !es_invisible(c)
        };
        if !sale {
            return None;
        }
        previo = Some(neutralizar(c, conservar_saltos));
        previo
    })
}

/// Texto de otro nodo listo para enseñar: en una línea, sin controles ni invisibles y con `tope`
/// caracteres como mucho.
///
/// Por qué: los campos remotos se imprimen en el contexto del agente y en la consola. Un salto de
/// línea permite fabricar un bloque con apariencia de otro origen, un ESC inyecta secuencias ANSI, un
/// carácter invisible esconde órdenes y 250 KB de texto inundan el contexto. Los topes son los de
/// `captura::lint` (dueño de la medida de un Spark legítimo; allí en UTF-16 y aquí en caracteres, que
/// nunca son más), de modo que lo legítimo sale byte a byte igual.
#[must_use]
pub fn sanear_texto(texto: &str, tope: usize) -> String {
    depurar(texto, false).take(tope).collect()
}

/// Como [`sanear_texto`], sin tope y con sus saltos de línea y tabuladores: para comparar con lo
/// guardado, no para enseñar.
#[must_use]
pub fn sanear_multilinea(texto: &str) -> String {
    depurar(texto, true).collect()
}

/// El nombre de un origen ajeno: una línea de [`TOPE_ORIGEN`] caracteres como mucho, sin espacios en
/// los bordes. Vacío si no queda nada que se vea.
#[must_use]
pub fn sanear_origen(nombre: &str) -> String {
    let limpio = sanear_texto(nombre, TOPE_ORIGEN);
    if parece_vacio(&limpio) {
        String::new()
    } else {
        limpio.trim().to_owned()
    }
}

/// ¿No se vería nada de este texto ya saneado? El braille vacío (U+2800) cuenta como hueco.
#[must_use]
pub fn parece_vacio(texto: &str) -> bool {
    texto
        .chars()
        .all(|c| c.is_whitespace() || es_unidor(c) || c == FORMA_DE_EMOJI || c == '\u{2800}')
}

/// Un campo de UNA línea (topic, trigger, identificador de cliente...) listo para imprimir en un
/// terminal: sin controles ni saltos, sin recortar (el recorte es de quien presenta).
#[must_use]
pub fn para_terminal(texto: &str) -> String {
    texto.chars().map(|c| neutralizar(c, false)).collect()
}

/// Como [`para_terminal`] para un texto que puede ser multilínea (la lección o la evidencia de un
/// Spark): conserva `\n` y `\t` y neutraliza el resto, incluido `\r`, que reescribe el inicio de
/// la línea.
#[must_use]
pub fn para_terminal_multilinea(texto: &str) -> String {
    texto.chars().map(|c| neutralizar(c, true)).collect()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn los_controles_y_los_separadores_pasan_a_espacio() {
        let sucio = "a\u{1b}[31mb\nc\u{2028}d\u{7f}e\u{9b}f\r";
        assert_eq!(para_terminal(sucio), "a [31mb c d e f ");
        assert_eq!(sanear_texto(sucio, 3), "a [");
    }

    #[test]
    fn lo_legitimo_sale_igual_y_el_multilinea_conserva_saltos_y_tabuladores() {
        assert_eq!(para_terminal("Ñandú · ✓ ok"), "Ñandú · ✓ ok");
        assert_eq!(
            para_terminal_multilinea("uno\n\tdos\u{1b}]52;c;x\u{7}\rtres"),
            "uno\n\tdos ]52;c;x  tres"
        );
    }
}
