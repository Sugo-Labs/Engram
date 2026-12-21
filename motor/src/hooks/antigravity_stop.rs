//! Hook `Stop` de Antigravity (porte de `bin/hook-antigravity-stop.js`): cierre de turno con el
//! mismo recordatorio de mantenimiento que Claude Code, en la variante de salida de este host.
//!
//! La decisión es la de `super::stop::decidir` (un solo dueño de «¿hay materia?» y del límite de
//! frecuencia); aquí solo se declara lo propio de Antigravity: cerrojo por conversación, sin
//! bypass de lo urgente (este contrato no trae `stop_hook_active`, así que el límite es la única
//! defensa anti-bucle), recordatorio con «✓» y la evidencia de sesión, que ya no se lee de la base
//! (D-2): se pide al demonio con el evento `antigravity-evidencia`.
//!
//! Solo hay turno que cosechar cuando la razón de terminación es `no_tool_call`; tope de
//! invocaciones o de tokens, error, cancelación u otra razón son cierres anómalos donde pedir la
//! evaluación solo añadiría ruido y una invocación más.
//!
//! Fail-safe: nunca bloquea el cierre por un fallo propio. Cualquier error, demonio caído o tope de
//! tiempo da `{}` con salto final y código 0.
//!
//! Puerta pública: [`ejecutar`].

use super::antigravity::{conversacion_del_payload, transcript_del_payload};
use super::antigravity_rele::{evento_o_vacio, pedir};
use super::demonio::con_limite;
use super::rele::tope_bajo_el_host;
use super::stop::{decidir, Cierre};
use super::textos_cierre::recordatorio_antigravity;
use super::{Contexto, Resultado};
use crate::compat_js::{a_cadena_js, a_minusculas, recortar_js};
use crate::instalador::hooks_antigravity::timeout_antigravity;
use crate::json::{objeto, Valor};
use std::time::Duration;

/// Tope propio: el timeout que el host concede a `Stop` menos el margen común de los hooks (único
/// dueño: `tope_bajo_el_host`). Una constante propia se desfasaba al cambiar el plazo cableado.
fn limite() -> Duration {
    tope_bajo_el_host(timeout_antigravity("Stop"))
}

/// Única razón de terminación con un turno normal que cosechar.
const RAZON_EVALUABLE: &str = "no_tool_call";

/// Prefijo con el que el host nombra sus razones (`EXECUTOR_TERMINATION_REASON_NO_TOOL_CALL`).
const PREFIJO_RAZON: &str = "executor_termination_reason_";

/// `String(razon ?? '').trim().toLowerCase()` sin el prefijo del host.
fn razon_normalizada(evento: &Valor) -> String {
    let crudo = match evento.campo("terminationReason") {
        None | Some(Valor::Nulo) => String::new(),
        Some(v) => a_cadena_js(v),
    };
    let minuscula = a_minusculas(recortar_js(&crudo));
    minuscula
        .strip_prefix(PREFIJO_RAZON)
        .map_or_else(|| minuscula.clone(), str::to_string)
}

/// Hook `Stop` de Antigravity.
pub fn ejecutar(ctx: &mut Contexto, crudo: &str) -> Resultado {
    // Mismo interruptor que el `Stop` de Claude Code: quien apaga el recordatorio lo apaga en
    // todos sus clientes. Salida muda (Node salía con `process.exit(0)` sin escribir nada).
    if ctx.config.texto("ENGRAM_STOP_HOOK_DISABLE") == Some("1") {
        return Resultado::muda();
    }
    let ctx = ctx.clone();
    let crudo = crudo.to_string();
    con_limite(limite(), move || servir(&ctx, &crudo)).unwrap_or_else(|| {
        Resultado::vacio()
            .con_salto()
            .con_aviso("[antigravity-stop hook] timeout")
    })
}

fn servir(ctx: &Contexto, crudo: &str) -> Resultado {
    let evento = evento_o_vacio(crudo);
    if razon_normalizada(&evento) != RAZON_EVALUABLE {
        return Resultado::vacio().con_salto();
    }
    let conversacion = conversacion_del_payload(&evento, &ctx.config);

    // El transcript de Antigravity no tiene el formato que analiza la sonda, así que sin evidencia
    // de sesión caía en «asumir materia» y pedía evaluar el termómetro hasta en un «Hola». Un
    // turno cuenta solo si hubo recall por turno (el arranque no suma): 0 turnos, cierre libre.
    // Cualquier fallo de lectura deja la evidencia ausente y se conserva el fail-safe histórico.
    let evidencia = match pedir(
        ctx,
        "antigravity-evidencia",
        &evento,
        &conversacion,
        None,
        &mut Vec::new(),
    )
    .as_str()
    {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    };

    let recordatorio = recordatorio_antigravity();
    let motivo = decidir(
        ctx,
        &Cierre {
            continuacion_forzada: false,
            transcript: transcript_del_payload(&evento),
            sesion: Some(&conversacion),
            clave_cerrojo: &format!("Stop:{conversacion}"),
            urgente_salta_limite: false,
            evidencia_sin_transcript: evidencia,
            recordatorio: &recordatorio,
        },
    );
    match motivo {
        Some(razon) => Resultado::json(&objeto([
            ("decision", Valor::Texto("continue".to_string())),
            ("reason", Valor::Texto(razon)),
        ]))
        .con_salto(),
        None => Resultado::vacio().con_salto(),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    fn razon(texto: &str) -> String {
        razon_normalizada(&leer(texto).unwrap())
    }

    #[test]
    fn la_razon_se_normaliza_como_en_node() {
        assert_eq!(
            razon(r#"{"terminationReason":"no_tool_call"}"#),
            "no_tool_call"
        );
        assert_eq!(
            razon(r#"{"terminationReason":" EXECUTOR_TERMINATION_REASON_NO_TOOL_CALL "}"#),
            "no_tool_call"
        );
        assert_eq!(razon(r#"{}"#), "");
        assert_eq!(razon(r#"{"terminationReason":null}"#), "");
        // El prefijo solo se retira al principio.
        assert_eq!(
            razon(r#"{"terminationReason":"x_executor_termination_reason_y"}"#),
            "x_executor_termination_reason_y"
        );
    }

    #[test]
    fn una_razon_anomala_cierra_libre_sin_tocar_nada() {
        for crudo in [
            "",
            "no es json",
            r#"{"terminationReason":"max_invocations"}"#,
        ] {
            let r = servir(
                &Contexto::nuevo(
                    crate::config::Config::desde_pares(std::iter::empty::<(String, String)>()),
                    crate::rutas::Rutas::desde_raiz("/raiz-que-no-existe"),
                ),
                crudo,
            );
            assert_eq!(r.stdout, "{}\n", "{crudo:?}");
            assert_eq!(r.codigo, 0);
        }
    }
}
