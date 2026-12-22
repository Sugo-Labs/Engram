//! Lado del proceso del hook de los pendientes: qué se ve desde aquí de lo que ha hecho el asistente
//! (un commit recién guardado, un turno que acaba) y la pregunta al demonio, que es quien sabe qué
//! pendientes hay. Sin demonio en marcha no se arranca ninguno: se calla.
//!
//! Los nombres que viajan son de [`crate::pendientes::avisos`].
//!
//! Puerta pública: [`tras_herramienta`], [`tras_commit`], [`al_acabar_turno`].

use std::time::Duration;

use super::demonio::{con_limite, pedir_hook_sin_arrancar, Desenlace, Peticion};
use super::orden_git::{mensaje_de_commit, mensaje_guardado, CONSOLAS};
use super::rele::{superficie_de, tope_bajo_el_host};
use super::Contexto;
use crate::compat_js::recortar_js;
use crate::instalador::hooks_claude::timeout_de;
use crate::json::Valor;
use crate::pendientes::activos;
use crate::pendientes::avisos::{
    payload, CommitGuardado, TurnoAcabado, EVENTO_CIERRE_TURNO, EVENTO_TRAS_COMMIT,
};

/// Cliente que declara el adaptador de Claude Code.
const CLIENTE: &str = "claude-code";

/// Pregunta al demonio y devuelve lo que haya que decirle al modelo.
fn pedir(
    ctx: &Contexto,
    evento: &'static str,
    cliente: &'static str,
    enviado: Valor,
    limite: Duration,
) -> Option<String> {
    let ctx = ctx.clone();
    let desenlace = con_limite(limite, move || {
        pedir_hook_sin_arrancar(
            &ctx,
            &Peticion {
                hook: evento,
                sesion: enviado.campo("session_id"),
                payload: &enviado,
                cliente_id: Some(cliente),
                superficie: superficie_de(&ctx, Some(cliente)),
                ambito: None,
            },
        )
    })?;
    match desenlace {
        Desenlace::Servido(r) => r.salida_texto().filter(|t| !recortar_js(t).is_empty()),
        Desenlace::Desactivado | Desenlace::Inalcanzable(_) => None,
    }
}

/// La orden de consola de un evento de herramienta de Claude Code, si es de una consola.
fn orden_de(entrada: &Valor) -> Option<&str> {
    let herramienta = entrada.campo("tool_name")?.como_texto()?;
    if !CONSOLAS.contains(&herramienta) {
        return None;
    }
    entrada.campo("tool_input")?.campo("command")?.como_texto()
}

/// ¿Es un evento de una consola? Con ellas nadie más tiene nada que hacer: ni los taps ni las guardas.
pub(super) fn es_de_consola(entrada: &Valor) -> bool {
    entrada
        .campo("tool_name")
        .and_then(Valor::como_texto)
        .is_some_and(|h| CONSOLAS.contains(&h))
}

/// El commit que acaba de guardar la orden de un `PostToolUse` de Claude Code, si guardó alguno.
fn commit_de(entrada: &Valor) -> Option<CommitGuardado> {
    let de_la_orden = mensaje_de_commit(orden_de(entrada)?)?;
    let respuesta = entrada.campo("tool_response");
    // Una orden que falló puede llegar aquí con el error como texto suelto; una cortada, con su marca.
    let cortada = respuesta.and_then(|r| r.campo("interrupted")) == Some(&Valor::Booleano(true));
    if cortada || matches!(respuesta, Some(Valor::Texto(_))) {
        return None;
    }
    let salida: Vec<&str> = ["stdout", "stderr"]
        .into_iter()
        .filter_map(|campo| respuesta?.campo(campo)?.como_texto())
        .collect();
    let mensaje = mensaje_guardado(de_la_orden, &salida.join("\n"))?;
    Some(CommitGuardado {
        mensaje,
        en_subagente: entrada
            .campo("agent_id")
            .and_then(Valor::como_texto)
            .is_some_and(|a| !a.is_empty()),
    })
}

/// `PostToolUse` de Claude Code: la nota si la orden acaba de guardar un commit.
pub fn tras_herramienta(ctx: &Contexto, entrada: &Valor) -> Option<String> {
    tras_commit(
        ctx,
        CLIENTE,
        entrada.campo("session_id"),
        entrada.campo("cwd").and_then(Valor::como_texto),
        &commit_de(entrada)?,
        tope_bajo_el_host(timeout_de("hook-posttooluse.js")),
    )
}

/// La nota del demonio para un commit de cualquier cliente.
pub(super) fn tras_commit(
    ctx: &Contexto,
    cliente: &'static str,
    sesion: Option<&Valor>,
    carpeta: Option<&str>,
    commit: &CommitGuardado,
    limite: Duration,
) -> Option<String> {
    if !activos(&ctx.config) {
        return None;
    }
    let enviado = payload(sesion, carpeta, commit.campos());
    pedir(ctx, EVENTO_TRAS_COMMIT, cliente, enviado, limite)
}

/// Lo que hay que pedirle al asistente antes de cerrar el turno.
pub fn al_acabar_turno(
    ctx: &Contexto,
    sesion: Option<&str>,
    carpeta: Option<&str>,
    turno: &TurnoAcabado,
) -> Option<String> {
    if !activos(&ctx.config) {
        return None;
    }
    let sesion = Valor::Texto(sesion.filter(|s| !s.is_empty())?.to_string());
    let enviado = payload(Some(&sesion), carpeta, turno.campos());
    let limite = tope_bajo_el_host(timeout_de("hook-stop.js"));
    pedir(ctx, EVENTO_CIERRE_TURNO, CLIENTE, enviado, limite)
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    #[test]
    fn el_commit_se_da_por_guardado_segun_lo_que_devuelve_la_consola() {
        let mensaje = |orden: &str, respuesta: &str| {
            let evento = format!(
                r#"{{"tool_name":"PowerShell","tool_input":{{"command":"{orden}"}},"tool_response":{respuesta}}}"#
            );
            commit_de(&leer(&evento).unwrap()).map(|c| c.mensaje)
        };
        let (con, sin) = ("git commit -m 'Uno'; git status", "git commit --amend");
        let bien = r#"{"stdout":"[master 1a2b3c4] Dos","stderr":""}"#;
        assert_eq!(mensaje(con, bien).as_deref(), Some("Uno"));
        assert_eq!(mensaje(sin, bien).as_deref(), Some("Dos"));
        for mal in [
            r#"{"stdout":"nothing to commit, working tree clean","stderr":""}"#,
            r#"{"stdout":"On branch master","stderr":"fatal: cannot lock ref"}"#,
            r#"{"stdout":"","stderr":"","interrupted":true}"#,
            r#""Error: exit 1""#,
        ] {
            assert_eq!(mensaje(con, mal), None, "{mal}");
        }
        assert_eq!(mensaje(sin, r#"{"stdout":"","stderr":""}"#), None);
    }
}
