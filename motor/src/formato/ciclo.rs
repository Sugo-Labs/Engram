//! Textos de respuesta de las herramientas del ciclo de vida (`forget`, `supersede`,
//! `unsupersede`), byte a byte los de `handleForget`, `handleSupersede` y `handleUnsupersede` de
//! Node. La herramienta decide qué pasó; aquí vive cómo se cuenta.
//!
//! Puerta pública: [`no_existe`], [`cadena_bloqueada`], [`cadena_borrada`], [`borrada`],
//! [`sustituida`], [`linea_auto_supersede`], [`desupersedida`], [`no_desupersedida`],
//! [`AUTO_DESHABILITADO`], [`AUTO_SIN_VERDAD`], [`auto_tope`].

use super::como_frase;
use crate::almacen::IdMemoria;

/// `No existe memoria con id=N.` (`id` en el formato de un `Number`).
pub fn no_existe(id: &str) -> String {
    format!("No existe memoria con id={id}.")
}

/// Explicación de por qué no se borra un eslabón con predecesores sin `cascade`.
pub fn cadena_bloqueada(id: IdMemoria, longitud: usize, cadena: &str, en_cascada: usize) -> String {
    let rama = if en_cascada > longitud {
        format!(" La cadena incluye rama(s) de merge (supersede N→1) que no salen en este resumen lineal: cascade:true borrará {en_cascada} en total.")
    } else {
        String::new()
    };
    [
        format!("La memoria id={id} es cabeza/eslabón de una cadena de supersede de"),
        format!("{longitud} eslabones en su spine ({cadena}, orden root→head). Esa"),
        "cadena protege la auditoría del refinamiento, así que no puede borrarse suelta"
            .to_string(),
        "sin romper la referencia (por eso fallaba antes con «FOREIGN KEY constraint".to_string(),
        format!("failed»). Para borrarla ENTERA pasa cascade:true — borrará {en_cascada}"),
        format!("eslabón(es) y es IRREVERSIBLE.{rama}"),
    ]
    .join(" ")
}

/// `Cadena de supersede borrada: N eslabones (…): a → b.`
pub fn cadena_borrada(ids: &[IdMemoria]) -> String {
    let lista: Vec<String> = ids.iter().map(ToString::to_string).collect();
    format!(
        "Cadena de supersede borrada: {} eslabones (orden FK-seguro hojas→head): {}.",
        ids.len(),
        lista.join(" → ")
    )
}

/// `Memoria id=N eliminada.`
pub fn borrada(id: IdMemoria) -> String {
    format!("Memoria id={id} eliminada.")
}

/// `Memoria id=V marcada como sustituida por id=N[ (auto-ship, …)].`
pub fn sustituida(vieja: IdMemoria, nueva: IdMemoria, auto: bool) -> String {
    format!(
        "Memoria id={vieja} marcada como sustituida por id={nueva}{}.",
        if auto {
            " (auto-ship, reversible con `unsupersede`)"
        } else {
            ""
        }
    )
}

/// Rastro de un supersede automático (Node lo escribía por `stderr`).
pub fn linea_auto_supersede(vieja: IdMemoria, nueva: IdMemoria, motivo: &str) -> String {
    let motivo = como_frase(motivo);
    format!("[engram auto-supersede] #{vieja}→#{nueva} (auto-ship): {motivo} Revertir: unsupersede {vieja}")
}

/// Rechazo del carril automático con el interruptor apagado.
pub const AUTO_DESHABILITADO: &str = "supersede: el carril AUTO (origin=auto-*) está DESHABILITADO (ENGRAM_AUTO_SUPERSEDE off). Aplica el supersede manual (sin `origin`) o enciende el flag tras revisar el log.";

/// Rechazo del carril automático sin verdad terreno en el motivo.
pub const AUTO_SIN_VERDAD: &str = "supersede auto-ship: requiere GROUND-TRUTH verificable en `reason` (cita del commit / entrada de CHANGELOG / test que prueba el cambio de estado). Sin prueba no es Clase A → aplícalo manual.";

/// Rechazo del carril automático con el tope gastado.
pub fn auto_tope(maximo: u32) -> String {
    format!("supersede auto-ship: tope de {maximo} auto-supersedes por proceso alcanzado (anti-cascada #315). Aplica los siguientes manuales o revisa por qué hay tantos.")
}

/// `Auto-supersede revertido: …`.
pub fn desupersedida(vieja: IdMemoria, era_de: Option<IdMemoria>) -> String {
    let de = era_de.map_or("null".to_string(), |i| i.to_string());
    format!("Auto-supersede revertido: id={vieja} vuelve a ser versión viva (estaba sustituida por id={de}).")
}

/// `No se revirtió id=N: motivo.`
pub fn no_desupersedida(vieja: IdMemoria, motivo: &str) -> String {
    format!("No se revirtió id={vieja}: {motivo}.")
}
