//! Hook `SubagentStop`: cosecha de aprendizajes al cierre de un subagente.
//!
//! Al cerrar un subagente se le pide, una sola vez, que añada a su informe los
//! aprendizajes generalizables con el formato que exige `remember`; la cabeza decide
//! después qué guardar. Además deja una línea en el registro del canary (siempre,
//! también cuando no inyecta) para poder medir si la cosecha rinde o hay que podarla.
//!
//! Puerta pública: [`ejecutar`], [`TEXTO_COSECHA`].

use super::canario::{registrar, texto_o_nulo};
use super::cerrojo::{cerrojo_vigente, ruta_cerrojo, sellar_cerrojo};
use super::esqueleto::adaptador;
use super::guardas::cliente as guardas;
use super::{Contexto, Resultado};
use crate::compat_js::ahora_ms;
use crate::error::ErrorHook;
use crate::json::{Objeto, Valor};

/// Instrucción que se inyecta al subagente. BREVE a propósito: llega cuando el
/// subagente ya tiene su informe en la cabeza y compite por atención con la respuesta
/// final; un bloque largo se leería como una tarea nueva y descarrilaría el cierre. El
/// formato de una línea por aprendizaje son los tres campos que `remember` exige, y la
/// cláusula «si no hubo nada, no añadas la sección» impide que un agente servicial
/// rellene siempre el hueco (una cosecha que siempre produce algo no informa).
pub const TEXTO_COSECHA: &str = concat!(
    "🎓 [SUGO Engram — cosecha al cierre] Antes de entregar tu informe final: ",
    "¿aprendiste en esta tarea algo GENERALIZABLE y con evidencia real (patrón, causa raíz, ",
    "antipatrón, decisión de diseño con su porqué)? Si es que sí, añade al final del informe una ",
    "sección «## Aprendizajes candidatos» con UNA línea por aprendizaje en el formato ",
    "`trigger: … | lesson: … | evidence: …`. NO llames tú a `remember`: decide la cabeza. ",
    "Si no hubo nada generalizable —o solo aplicaste reglas que ya conocías—, NO añadas la ",
    "sección ni la menciones."
);

/// Campo de la entrada si es texto; cualquier otro tipo cuenta como ausente.
fn texto_de<'a>(entrada: &'a Valor, campo: &str) -> Option<&'a str> {
    entrada.campo(campo).and_then(Valor::como_texto)
}

/// Lógica del hook.
pub fn ejecutar(ctx: &mut Contexto, crudo: &str) -> Resultado {
    adaptador("hook-subagent-stop", crudo, |entrada| {
        if entrada.es_nulo() {
            return Err(ErrorHook::EntradaNula { campo: "agent_id" });
        }
        // El demonio borra las marcas de las capas de este peón: su contexto muere con él.
        guardas::cierra_peon(ctx, entrada);
        let agente = texto_de(entrada, "agent_id");
        let sesion = texto_de(entrada, "session_id");
        let motivo = texto_de(entrada, "stop_reason");
        let texto = decidir(ctx, agente, sesion, motivo);

        // Telemetría DESPUÉS de decidir para poder registrar `injected` (el cerrojo ya
        // se resolvió) y ANTES de emitir; se escribe siempre, también sin inyección.
        if let Some(ruta) = ctx.registro_canary() {
            registrar(
                &ruta,
                "subagent_stop",
                vec![
                    ("session_id", texto_o_nulo(entrada, "session_id")),
                    ("agent_id", texto_o_nulo(entrada, "agent_id")),
                    ("agent_type", texto_o_nulo(entrada, "agent_type")),
                    ("stop_reason", texto_o_nulo(entrada, "stop_reason")),
                    ("injected", Valor::Booleano(!texto.is_empty())),
                ],
            );
        }
        if texto.is_empty() {
            return Ok(Resultado::vacio());
        }
        Ok(Resultado::json(&Valor::Objeto(Objeto::desde_pares(vec![
            (
                "hookSpecificOutput".to_string(),
                Valor::Objeto(Objeto::desde_pares(vec![
                    (
                        "hookEventName".to_string(),
                        Valor::Texto("SubagentStop".to_string()),
                    ),
                    (
                        "additionalContext".to_string(),
                        Valor::Texto(texto.to_string()),
                    ),
                ])),
            ),
        ]))))
    })
}

/// Decide si inyectar el recordatorio; `""` = no inyectar.
///
/// Orden de Node: interruptor `ENGRAM_SUBAGENT_STOP_DISABLE=1`; cancelación del usuario
/// (`user_cancel`: no hay nada que cosechar y el toque solo retrasaría un cierre que se
/// pidió abortar; los demás motivos, `max_tokens` incluido, sí cosechan porque un
/// subagente sin presupuesto suele ser el que más ha averiguado); cerrojo.
///
/// ANTI-BUCLE: el recordatorio pide al subagente que AMPLÍE su informe, o sea que
/// siga hablando, y hablar de nuevo puede disparar otro `SubagentStop`. Sin cerrojo sería un
/// bucle infinito de cierres. Con ventana infinita el disparo es ÚNICO por subagente: a
/// partir del segundo cierre el hook devuelve `{}` y el subagente cierra libre, incluso
/// pasado un año. El contrato no trae una señal tipo `stop_hook_active`, así que el
/// estado lo pone el propio hook.
fn decidir(
    ctx: &Contexto,
    agente: Option<&str>,
    sesion: Option<&str>,
    motivo: Option<&str>,
) -> &'static str {
    if ctx.config.texto("ENGRAM_SUBAGENT_STOP_DISABLE") == Some("1") {
        return "";
    }
    if motivo == Some("user_cancel") {
        return "";
    }
    // `agentId || 'sin-id'`: la cadena vacía también cae a `sin-id`.
    let agente = agente.filter(|a| !a.is_empty()).unwrap_or("sin-id");
    let clave = format!("SubagentStop:{}:{agente}", sesion.unwrap_or("default"));
    let cerrojo = ruta_cerrojo(&clave, "engram-subagent-stop", &ctx.temporal());
    let ahora = ahora_ms();
    if cerrojo_vigente(&cerrojo, f64::INFINITY, ahora as f64) {
        return "";
    }
    sellar_cerrojo(&cerrojo, ahora);
    TEXTO_COSECHA
}
