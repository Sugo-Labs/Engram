//! Hook `Stop` de Antigravity: cierre de turno SIEMPRE libre, con una línea de telemetría.
//!
//! Por qué nunca bloquea: el host de Antigravity rechaza la respuesta vacía, así que obligar a
//! continuar con un recordatorio de mantenimiento cuesta una invocación completa del modelo por
//! turno (que además contesta con un «✓» y puede dejar la respuesta real como paso intermedio).
//! Además su transcript no tiene el formato que analiza la sonda del `Stop` de Claude Code, de modo
//! que la decisión no tendría materia fiable en que apoyarse. El termómetro de utilidad queda como
//! medida a posteriori del canario; el modelo no recibe aviso alguno.
//!
//! La salida es la del cierre normal del host: `{}` con salto final y código 0, jamás una
//! decisión de continuar. Lo único que hace el hook es anotar en el registro del canario una línea
//! por cierre (conversación y razón de terminación); es un anexo local de mejor esfuerzo, sin
//! demonio ni espera, que no puede retrasar ni impedir el cierre.
//!
//! Puerta pública: [`ejecutar`].

use super::antigravity::conversacion_del_payload;
use super::antigravity_rele::evento_o_vacio;
use super::canario::registrar;
use super::{Contexto, Resultado};
use crate::compat_js::{a_cadena_js, a_minusculas, recortar_js};
use crate::json::Valor;

/// Tipo de la línea del registro del canario por cada cierre de turno.
const TIPO_CIERRE: &str = "antigravity_stop";

/// Prefijo con el que el host nombra sus razones (`EXECUTOR_TERMINATION_REASON_NO_TOOL_CALL`).
const PREFIJO_RAZON: &str = "executor_termination_reason_";

/// Razón de terminación del host sin espacios, en minúsculas y sin su prefijo; vacía si falta.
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
    // Mismo interruptor que el `Stop` de Claude Code: apaga el enganche entero, telemetría incluida.
    if ctx.config.texto("ENGRAM_STOP_HOOK_DISABLE") == Some("1") {
        return Resultado::muda();
    }
    let evento = evento_o_vacio(crudo);
    if let Some(ruta) = ctx.registro_canary() {
        registrar(
            &ruta,
            TIPO_CIERRE,
            vec![
                (
                    "session_id",
                    Valor::Texto(conversacion_del_payload(&evento, &ctx.config)),
                ),
                ("reason", Valor::Texto(razon_normalizada(&evento))),
            ],
        );
    }
    Resultado::vacio().con_salto()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::config::Config;
    use crate::json::leer;
    use crate::rutas::Rutas;

    fn razon(texto: &str) -> String {
        razon_normalizada(&leer(texto).unwrap())
    }

    /// Contexto con un registro del canario propio en una carpeta temporal de la prueba.
    fn contexto(nombre: &str) -> (Contexto, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("engram-agy-stop-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let registro = dir.join("hook.log");
        let pares = vec![(
            "ENGRAM_HOOK_LOG".to_string(),
            registro.to_string_lossy().into_owned(),
        )];
        (
            Contexto::nuevo(Config::desde_pares(pares), Rutas::desde_raiz(&dir)),
            dir,
        )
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

    /// Ningún cierre pide continuar, sea cual sea la razón, la entrada o `continuationActive`:
    /// la salida es siempre `{}` con código 0 y sin una palabra del recordatorio.
    #[test]
    fn el_cierre_siempre_es_libre() {
        let (mut ctx, dir) = contexto("libre");
        for crudo in [
            "",
            "no es json",
            r#"{"conversationId":"c1","terminationReason":"no_tool_call"}"#,
            r#"{"conversationId":"c1","terminationReason":"EXECUTOR_TERMINATION_REASON_NO_TOOL_CALL","continuationActive":true}"#,
            r#"{"conversationId":"c1","terminationReason":"no_tool_call","continuationActive":false}"#,
            r#"{"conversationId":"c1","terminationReason":"max_invocations"}"#,
        ] {
            let r = ejecutar(&mut ctx, crudo);
            assert_eq!(r.stdout, "{}\n", "{crudo:?}");
            assert_eq!(r.codigo, 0, "{crudo:?}");
            assert!(!r.stdout.contains("continue"), "{crudo:?}");
            assert!(!r.stdout.contains('✓'), "{crudo:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Un cierre deja una línea en el registro con la conversación y la razón normalizada.
    #[test]
    fn cada_cierre_deja_su_linea_de_telemetria() {
        let (mut ctx, dir) = contexto("telemetria");
        let _ = ejecutar(
            &mut ctx,
            r#"{"conversationId":"c7","terminationReason":"EXECUTOR_TERMINATION_REASON_NO_TOOL_CALL"}"#,
        );
        let _ = ejecutar(
            &mut ctx,
            r#"{"conversationId":"c8","terminationReason":"cancelled"}"#,
        );
        let texto = std::fs::read_to_string(dir.join("hook.log")).unwrap();
        let lineas: Vec<Valor> = texto.lines().map(|l| leer(l).unwrap()).collect();
        assert_eq!(lineas.len(), 2);
        for (linea, sesion, motivo) in [
            (&lineas[0], "c7", "no_tool_call"),
            (&lineas[1], "c8", "cancelled"),
        ] {
            assert_eq!(
                linea.campo("type").and_then(Valor::como_texto),
                Some(TIPO_CIERRE)
            );
            assert_eq!(
                linea.campo("session_id").and_then(Valor::como_texto),
                Some(sesion)
            );
            assert_eq!(
                linea.campo("reason").and_then(Valor::como_texto),
                Some(motivo)
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn el_interruptor_apaga_el_enganche_entero() {
        let (mut ctx, dir) = contexto("apagado");
        ctx.config = Config::desde_pares(vec![
            ("ENGRAM_STOP_HOOK_DISABLE".to_string(), "1".to_string()),
            (
                "ENGRAM_HOOK_LOG".to_string(),
                dir.join("hook.log").to_string_lossy().into_owned(),
            ),
        ]);
        assert_eq!(ejecutar(&mut ctx, "{}"), Resultado::muda());
        assert!(!dir.join("hook.log").exists());
        let _ = std::fs::remove_dir_all(dir);
    }
}
