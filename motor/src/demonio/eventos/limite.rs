//! `toque-limite` (`runToqueLimiteHook`): pide al reloj de toques que despierte a ESTA sesión cuando
//! se reponga el límite de uso. La regla es del reloj ([`Reloj::programar_limite`]); aquí solo se
//! traduce el evento a su petición.
//!
//! Accesorio por diseño: jamás falla hacia el hook. Devuelve si hay que rearmar el temporizador
//! (se programó una fila), que es lo único que el demonio necesita saber.
//!
//! Puerta pública: [`toque_limite`].

use super::{EntornoEvento, Entrada};
use crate::demonio::reloj_toques::{Programacion, Reloj, SenalDeLimite};
use crate::herramientas::contexto::Base;
use crate::json::Valor;

/// Programa la señal. `true` si quedó una fila nueva o movida y toca rearmar el reloj.
pub fn toque_limite<B: Base>(
    e: &EntornoEvento<'_, B>,
    reloj: &Reloj,
    entrada: &Entrada<'_>,
) -> bool {
    let sesion = match entrada.session_id {
        Some(Valor::Texto(s)) => s.as_str(),
        _ => "",
    };
    // `Number.isFinite(resetsAtMs)`: un valor que no es número (ni siquiera uno en texto) no vale.
    let reposicion = entrada
        .campo("resetsAtMs")
        .and_then(Valor::como_numero)
        .unwrap_or(f64::NAN);
    let ambito = entrada.client_scope.flatten();
    match reloj.programar_limite(
        e.base,
        e.config,
        e.documentos,
        &SenalDeLimite {
            sesion,
            reposicion_ms: reposicion,
            ambito,
        },
        e.ahora,
    ) {
        Ok(Programacion::Programada { .. }) => true,
        Ok(Programacion::Ignorada(_)) => false,
        Err(m) => {
            e.avisar(format!("[engram hook] toque-limite omitido: {m}"));
            false
        }
    }
}
