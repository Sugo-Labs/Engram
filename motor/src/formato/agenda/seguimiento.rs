//! Lo que se le dice al modelo para que los pendientes se digan y se cierren: la nota tras un commit,
//! lo que se le pregunta al acabar un turno y la línea que acompaña a la evaluación.
//!
//! Ninguno afirma que un pendiente esté hecho: el parecido solo lo señala y quien lo comprueba es el
//! modelo.
//!
//! Puerta pública (la reexporta [`super`]): [`nota_tras_commit`], [`orden_de_decirlos`],
//! [`pregunta_de_cierre`] y [`DE_PASO`].

use super::lista::linea_de_condicion;
use super::primer_mensaje::linea_dicha;
use crate::pendientes::eleccion::{Candidato, Dicho};

/// Se añade a una evaluación que ya va a pedir otra respuesta: por sí sola no abre ninguna.
pub const DE_PASO: &str = "\n\nSi has cumplido algo de la lista de pendientes, ciérralo ahora con `pending done` y su `proof`, sin escribir nada; díselo al usuario en una línea al empezar tu próxima respuesta.";

fn linea(c: &Candidato) -> String {
    let mut linea = format!("#{} · {}", c.fila.id, c.fila.trigger);
    if let Some(condicion) = &c.fila.condicion {
        linea.push_str(&format!(" · {}", linea_de_condicion(condicion)));
    }
    linea
}

/// La nota tras guardar un commit. Un subagente puede no tener la herramienta: entonces lo cuenta en
/// su informe y lo cierra quien lo lanzó.
pub fn nota_tras_commit(parecidos: &[&Candidato], en_subagente: bool) -> String {
    let lista: Vec<String> = parecidos.iter().map(|c| linea(c)).collect();
    let que_hacer = if en_subagente {
        "Si lo cumple y tienes la herramienta `pending`, ciérralo con `done` y su `proof`; si no la tienes, di en tu informe qué #id queda cumplido y con qué prueba. Si no tiene que ver, sigue sin mencionarlo."
    } else {
        "Compruébalo: si lo cumple, `pending done` con su `proof` y díselo al usuario en una línea; si lo deja a medias, `pending edit` con lo que falta; si no tiene que ver, sigue sin mencionarlo."
    };
    format!(
        "📋 Acabas de guardar un commit. ¿Cumple alguno de estos?\n{}\n{que_hacer}",
        lista.join("\n")
    )
}

/// Los que faltan por decir, cuando al acabar el turno no consta que se dijera la lista.
pub fn orden_de_decirlos(dichos: &[Dicho<'_>], ahora: i64) -> String {
    let lista: Vec<String> = dichos.iter().map(|d| linea_dicha(d, ahora)).collect();
    format!(
        "📋 Falta decirle al usuario estos pendientes. Díselos ahora en una lista corta con su #id, en su idioma, sin repetir lo que ya has contestado ni comentar esta nota:\n{}",
        lista.join("\n")
    )
}

/// Lo que se pregunta al acabar un turno que puede haber cumplido alguno.
pub fn pregunta_de_cierre(candidatos: &[&Candidato]) -> String {
    let lista: Vec<String> = candidatos.iter().map(|c| linea(c)).collect();
    format!(
        "📋 Puede que lo hecho en este turno cumpla algún pendiente:\n{}\nPara cada uno, según lo hecho de verdad: cumplido y comprobado, `pending done` con su `proof`; a medias, `pending edit` con lo que falta; no tiene que ver, nada. Si cierras alguno, díselo al usuario en una línea; si no, no escribas nada de esto.",
        lista.join("\n")
    )
}

#[cfg(test)]
#[path = "pruebas_seguimiento.rs"]
mod pruebas;
