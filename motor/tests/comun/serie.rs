//! Testigo de exclusión para las pruebas que lanzan relevos REALES dentro de un mismo binario.
//!
//! Dueño ÚNICO de la regla «un relevo real a la vez por proceso de pruebas»: quien lance
//! `engram relevo`, `engram instalar --trasladar…` o `--trasladar-desde…` toma [`un_relevo_a_la_vez`]
//! mientras dura la orden.

use std::sync::{Mutex, MutexGuard};

static RELEVO_REAL: Mutex<()> = Mutex::new(());

/// Guarda que serializa los relevos reales de un mismo proceso de pruebas; se suelta al salir de
/// su ámbito.
///
/// Causa raíz de que exista: cada relevo lista los procesos del sistema varias veces, y ese
/// listado se degrada mucho cuando hay varias consultas a la vez en una máquina lenta (decenas de
/// segundos por listado), hasta agotar el plazo de la prueba. No es un defecto del producto, donde
/// solo corre un relevo a la vez; por eso se resuelve aquí y no cambiando plazos ni código.
///
/// Tolera el envenenamiento: si una prueba falla con la guarda tomada, las demás deben seguir
/// ejecutándose, y el `Mutex<()>` no protege ningún dato que pueda quedar a medias.
pub fn un_relevo_a_la_vez() -> MutexGuard<'static, ()> {
    RELEVO_REAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
