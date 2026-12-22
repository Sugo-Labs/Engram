//! Líneas del registro del nodo: un objeto JSON con `event` y los campos que cuente cada suceso.
//!
//! Único dueño de la forma de la línea (como las del nodo de Node: `{event, ...}`), también para
//! las que escribe el enlace (el hilo de la Colmena). Jamás lleva secretos (claves,
//! `secreto_ask`, carnets): solo identificadores de conexión y de pregunta, cifras y motivos.

use super::Salida;
use crate::json::{escribir, Objeto, Valor};
use crate::saneado::sanear_texto;

/// Tope de cada texto de una línea: varios (motivos, dueños) los escribe otro nodo o el bróker.
const TOPE_DE_TEXTO: usize = 300;

/// La línea de registro de `evento` con `campos`, ya como texto.
pub(crate) fn linea_de_registro(evento: &str, campos: Vec<(&str, Valor)>) -> String {
    let mut o = Objeto::new();
    o.insertar("event", Valor::Texto(evento.to_owned()));
    for (clave, valor) in campos {
        let valor = match valor.como_texto() {
            Some(t) => Valor::Texto(sanear_texto(t, TOPE_DE_TEXTO)),
            None => valor,
        };
        o.insertar(clave, valor);
    }
    // El escritor solo falla por anidamiento excesivo, imposible con estos campos planos; si
    // ocurriera, la línea degradaría a su evento en vez de perderse.
    escribir(&Valor::Objeto(o)).unwrap_or_else(|_| evento.to_owned())
}

/// La línea de registro de `evento` con `campos`, lista para `Salida::Registrar`.
pub(super) fn linea(evento: &str, campos: Vec<(&str, Valor)>) -> Salida {
    Salida::Registrar(linea_de_registro(evento, campos))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn lo_que_escribe_otro_no_ensucia_el_registro() {
        let sucio = format!("ana\u{1b}[2J\u{202e}\n{}", "x".repeat(5_000));
        let l = linea_de_registro("e", vec![("from", Valor::Texto(sucio)), ("n", Valor::Nulo)]);
        assert!(l.starts_with(r#"{"event":"e","from":"ana [2J xxx"#), "{l}");
        assert!(l.ends_with(r#"xxx","n":null}"#) && l.len() < 400, "{l}");
    }
}
