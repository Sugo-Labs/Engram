//! Líneas del registro del nodo: un objeto JSON con `event` y los campos que cuente cada suceso.
//!
//! Único dueño de la forma de la línea (como las del nodo de Node: `{event, ...}`), también para
//! las que escribe el enlace (el hilo de la Colmena). Jamás lleva secretos (claves,
//! `secreto_ask`, carnets): solo identificadores de conexión y de pregunta, cifras y motivos.

use super::Salida;
use crate::json::{escribir, Objeto, Valor};

/// La línea de registro de `evento` con `campos`, ya como texto.
pub(crate) fn linea_de_registro(evento: &str, campos: Vec<(&str, Valor)>) -> String {
    let mut o = Objeto::new();
    o.insertar("event", Valor::Texto(evento.to_owned()));
    for (clave, valor) in campos {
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
