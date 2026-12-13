//! Contadores internos del motor que `health` enseña SOLO cuando dejan de ser cero.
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
    if partes.is_empty() {
        return;
    }
    informe.anadir(
        "motor",
        "Contadores internos del motor",
        Estado::Aviso,
        partes.join("; "),
        None,
    );
}
