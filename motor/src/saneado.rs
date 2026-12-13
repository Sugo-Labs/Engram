//! Dueño de cómo se neutraliza un texto ajeno antes de enseñarlo (al agente o a un terminal).
//!
//! Por qué (rust.md B.9, auditoría 09/12, M5-02): el corpus guarda texto que escribe un LLM
//! (`remember`) o que llega de ficheros importados y de nodos remotos de la Colmena. Impreso tal
//! cual, un ESC inyecta secuencias ANSI (reescribir pantalla, título de ventana, OSC 52 de
//! portapapeles) y un salto de línea fabrica una línea con aspecto de otro origen. Había dos
//! políticas (la de la sección de recall de la Colmena y ninguna en las órdenes de consola); vive
//! aquí una vez y todas las salidas la piden.
//!
//! Puerta pública: [`sanear_texto`], [`para_terminal`], [`para_terminal_multilinea`].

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

/// Acota un texto recibido a `tope` caracteres y convierte a espacio cada carácter de control.
///
/// Por qué: los campos remotos se imprimen tal cual en el contexto del agente y en la consola. Un
/// salto de línea permite fabricar un bloque con apariencia de otro origen, un ESC inyecta
/// secuencias ANSI y 250 KB de texto inundan el contexto. Los topes son los de `captura::lint`
/// (dueño de la medida de un Spark legítimo; allí en UTF-16 y aquí en caracteres, que nunca son
/// más: un texto dentro del tope del lint no se recorta), de modo que lo legítimo y sin controles
/// sale byte a byte igual.
#[must_use]
pub fn sanear_texto(texto: &str, tope: usize) -> String {
    texto
        .chars()
        .take(tope)
        .map(|c| neutralizar(c, false))
        .collect()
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
