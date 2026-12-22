//! El conjunto CERRADO de eventos que sirve `hook.event` y su despacho.
//!
//! Un `enum` y no una tabla de punteros: un evento nuevo es una variante y el compilador exige
//! tratarla en cada `match` (nombre y ejecución), sin comodín que lo esconda. Lo comparten el demonio
//! (que arma el entorno desde su estado) y la prueba diferencial (que lo arma desde un almacén
//! suelto): los dos corren exactamente el mismo código.
//!
//! Los cinco primeros son los de Node; los dos de Antigravity son propios de Rust (divergencia
//! D-184): en Node esa lógica vivía dentro del proceso de cada hook. El de las guardas de las capas
//! es el octavo y también propio de Rust, como los dos de los pendientes: tras un commit y al acabar un
//! turno.
//!
//! Puerta pública: [`Evento`], [`SalidaDeEvento`].

// Despachador (rust.md A.7): `Evento::nombre` y `Evento::ejecutar` son `match` exhaustivos. Con este lint, un `_` sobre un `enum` propio deja de
// compilar bajo `-D warnings`, y una variante nueva no se queda atendida por el comodín.
#![warn(clippy::wildcard_enum_match_arm)]

use super::antigravity::{sembrar_si_no_consta, sembrar_si_toca};
use super::guardas::guardas;
use super::pendientes::{cierre_turno, tras_commit};
use super::{
    post_model_switch, session_start, subagent_start, toque_limite, user_prompt, EntornoEvento,
    Entrada,
};
use crate::demonio::reloj_toques::Reloj;
use crate::herramientas::contexto::Base;
use crate::pendientes::avisos::{EVENTO_CIERRE_TURNO, EVENTO_TRAS_COMMIT};

/// Un evento de `hook.event`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evento {
    /// Turno de Claude Code (y de las cáscaras que lo reutilizan).
    UserPrompt,
    /// Inicio de sesión.
    SessionStart,
    /// Arranque de un subagente.
    SubagentStart,
    /// Cambio de modelo.
    PostModelSwitch,
    /// Despertar por límite de uso.
    ToqueLimite,
    /// `SessionStart` de Antigravity: siembra el arranque si la conversación no consta.
    AntigravitySession,
    /// Primera llamada de un turno de Antigravity: siembra si toca y anota el modelo.
    AntigravityPre,
    /// Freno de escritura, guarda de turno y marcado de las capas cargadas (`PreToolUse`,
    /// `PostToolUse` y `SubagentStop` de Claude Code).
    Guardas,
    /// Se acaba de guardar un commit: ¿cumple algún pendiente?
    TrasCommit,
    /// Acaba un turno: ¿se dijeron los pendientes?, ¿se ha cumplido alguno?
    CierreTurno,
}

/// Lo que devuelve un evento: el texto del hook y si hay que rearmar el reloj de toques.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SalidaDeEvento {
    /// Texto crudo que el hook imprime.
    pub texto: String,
    /// Se programó una fila en el reloj de toques.
    pub rearmar_toques: bool,
}

impl Evento {
    /// Todos, en el orden del contrato.
    pub const TODOS: [Evento; 10] = [
        Evento::UserPrompt,
        Evento::SessionStart,
        Evento::SubagentStart,
        Evento::PostModelSwitch,
        Evento::ToqueLimite,
        Evento::AntigravitySession,
        Evento::AntigravityPre,
        Evento::Guardas,
        Evento::TrasCommit,
        Evento::CierreTurno,
    ];

    /// Nombre con el que lo pide el cliente.
    pub fn nombre(self) -> &'static str {
        match self {
            Evento::UserPrompt => "user-prompt",
            Evento::SessionStart => "session-start",
            Evento::SubagentStart => "subagent-start",
            Evento::PostModelSwitch => "post-model-switch",
            Evento::ToqueLimite => "toque-limite",
            Evento::AntigravitySession => "antigravity-session",
            Evento::AntigravityPre => "antigravity-pre",
            Evento::Guardas => "guardas",
            Evento::TrasCommit => EVENTO_TRAS_COMMIT,
            Evento::CierreTurno => EVENTO_CIERRE_TURNO,
        }
    }

    /// El evento de ese nombre, si existe.
    pub fn desde_nombre(nombre: &str) -> Option<Self> {
        Self::TODOS.into_iter().find(|e| e.nombre() == nombre)
    }

    /// Ejecuta el evento con su entorno y su entrada.
    pub fn ejecutar<B: Base>(
        self,
        e: &EntornoEvento<'_, B>,
        reloj: &Reloj,
        entrada: &Entrada<'_>,
    ) -> SalidaDeEvento {
        let texto = |t: String| SalidaDeEvento {
            texto: t,
            rearmar_toques: false,
        };
        match self {
            Evento::UserPrompt => texto(user_prompt(e, entrada)),
            Evento::SessionStart => texto(session_start(e, entrada)),
            Evento::SubagentStart => texto(subagent_start(e, entrada)),
            Evento::PostModelSwitch => texto(post_model_switch(e, entrada)),
            Evento::ToqueLimite => SalidaDeEvento {
                texto: String::new(),
                rearmar_toques: toque_limite(e, reloj, entrada),
            },
            Evento::AntigravitySession => texto(sembrar_si_no_consta(e, entrada)),
            Evento::AntigravityPre => texto(sembrar_si_toca(e, entrada)),
            Evento::Guardas => texto(guardas(e, entrada)),
            Evento::TrasCommit => texto(tras_commit(e, entrada)),
            Evento::CierreTurno => texto(cierre_turno(e, entrada)),
        }
    }
}
