//! Contadores internos del motor que `health` enseña SOLO cuando dejan de ser cero (y el estado del
//! freno de las capas, con su propia comprobación).
//!
//! Por qué aquí y no en cada módulo: cada dueño cuenta lo suyo (rust.md B.4, nada falla en
//! silencio) pero un contador que nadie lee no sirve; `health` es el sitio donde el usuario ya
//! mira. Con todo a cero no se añade comprobación alguna, así que el informe de una instalación
//! sana es idéntico al de Node.
//!
//! Puerta pública (del módulo padre): `contadores`.

use super::informe::{Estado, Informe};
use crate::demonio::rest::incidencias_del_panel;
use crate::embeddings::tokenizador::fusiones_descartadas_en_proceso;
use crate::hooks::guardas::{denegaciones, fallos_internos};
use crate::inferencia::gpu::fallos_al_liberar;
use crate::inferencia::hilos::ayudantes_no_creados;
use crate::recall::anclajes::lecturas_fallidas;
use crate::tuberia::transporte::instancias_fallidas;

/// Añade una comprobación `motor` de aviso si algún contador interno es distinto de cero.
pub(super) fn contadores(informe: &mut Informe) {
    let mut partes = Vec::new();
    let mut anotar = |n: u64, texto: &str| {
        if n > 0 {
            partes.push(format!("{n} {texto}"));
        }
    };
    anotar(
        fallos_al_liberar(),
        "liberaciones de memoria de la GPU fallidas (se recupera al reiniciar el demonio)",
    );
    anotar(
        fusiones_descartadas_en_proceso(),
        "reglas de tokenización descartadas al cargar el modelo (los vectores podrían no coincidir)",
    );
    anotar(
        lecturas_fallidas(),
        "lecturas de anclajes fallidas por E/S (el recall puede estar usando valores de reserva)",
    );
    anotar(
        instancias_fallidas(),
        "instancias de la tubería sin preparar (un cliente nuevo puede no conectar)",
    );
    anotar(
        ayudantes_no_creados(),
        "hilos de cálculo que el sistema no dejó crear (la inferencia sigue con menos hilos)",
    );
    anotar(
        incidencias_del_panel(),
        "incidencias del panel REST (detalle en el registro del demonio)",
    );
    if !partes.is_empty() {
        informe.anadir(
            "motor",
            "Contadores internos del motor",
            Estado::Aviso,
            partes.join("; "),
            None,
        );
    }
    guardas(informe);
}

/// Añade el estado del freno de las capas SOLO si ha denegado algo o ha fallado. Va aparte de los
/// contadores de arriba porque una denegación no es un fallo: el freno cumpliendo su trabajo no
/// debe poner el informe en aviso, y un fallo interno (la escritura pasó sin que se pudiera
/// comprobar) sí. Los dos viven en el demonio que sirve las guardas, de modo que los ve la
/// herramienta `health`, que también corre en él.
fn guardas(informe: &mut Informe) {
    let (fallos, denegadas) = (fallos_internos(), denegaciones());
    if fallos == 0 && denegadas == 0 {
        return;
    }
    let mut partes = Vec::new();
    if denegadas > 0 {
        partes.push(format!(
            "{denegadas} herramientas frenadas por falta de la capa de preferencias o por confirmar en el mismo turno"
        ));
    }
    if fallos > 0 {
        partes.push(format!(
            "{fallos} fallos internos del freno (la herramienta pasó sin comprobarse; detalle en el registro del demonio)"
        ));
    }
    informe.anadir(
        "guardas",
        "Freno de capas de preferencias",
        if fallos > 0 {
            Estado::Aviso
        } else {
            Estado::Ok
        },
        partes.join("; "),
        None,
    );
}
