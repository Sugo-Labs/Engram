//! Hook `SessionEnd`: telemetría del cierre de sesión (porte de `bin/hook-session-end.js`) y
//! despedida del oído de esa sesión.
//!
//! Observacional y sin salida: anota el fin de sesión en el registro del canary cuando se cierra
//! la ventana, se hace `clear` o `logout`. No es fiable (el proceso puede morir sin dispararlo),
//! así que es mejor esfuerzo y la red de seguridad real es la purga de sesiones inactivas del
//! almacén. El handoff NO se guarda aquí (un hook no tiene modelo de lenguaje): lo dispara el
//! hook `Stop` al ver que el usuario se despide.
//!
//! Tras la telemetría pide al demonio `oido.despedir` para el `session_id` del evento: el oído de
//! esa sesión (el hook de larga vida del toque en el hombro) termina con ella en vez de quedarse
//! dormido para siempre. Mejor esfuerzo con tope corto ([`TOPE_DESPEDIDA`]) y SIN arrancar el
//! demonio: un fin de sesión jamás debe levantar uno, y sin demonio no hay oído que despedir. Si el
//! cliente muere sin disparar este hook, el oído sale igual por su vigilancia de ancestros
//! (`hooks::oido`).
//!
//! Puerta pública: [`ejecutar`], [`TOPE_DESPEDIDA`].

use super::canario::{registrar, texto_o_nulo};
use super::demonio::{con_limite, conectar_sin_arrancar, permitido};
use super::esqueleto::evento_crudo;
use super::oido::toque_encendido;
use super::{Contexto, Resultado};
use crate::compat_js::es_verdadero_js;
use crate::json::{objeto, Valor};
use std::time::Duration;

/// Tope de la despedida del oído (conexión, llamada y cierre): muy por debajo del tiempo que el
/// instalador da al hook (10 s), para que un demonio colgado no alargue el cierre del cliente.
pub const TOPE_DESPEDIDA: Duration = Duration::from_secs(3);

/// Lógica del hook. Opt-out con `ENGRAM_SESSION_END_HOOK_DISABLE=1`, que Node comprobaba antes
/// de leer la entrada (aquí da igual: el resultado es el mismo, salida muda).
pub fn ejecutar(ctx: &mut Contexto, crudo: &str) -> Resultado {
    if ctx.config.texto("ENGRAM_SESSION_END_HOOK_DISABLE") == Some("1") {
        return Resultado::muda();
    }
    let evento = evento_crudo(crudo);
    if es_verdadero_js(&evento) {
        if let Some(ruta) = ctx.registro_canary() {
            registrar(
                &ruta,
                "session_end",
                vec![
                    ("session_id", texto_o_nulo(&evento, "session_id")),
                    // Claude Code manda `reason`: clear, logout, prompt_input_exit u other.
                    ("reason", texto_o_nulo(&evento, "reason")),
                ],
            );
        }
    }
    if let Some(sesion) = evento
        .campo("session_id")
        .and_then(Valor::como_texto)
        .filter(|s| !s.is_empty())
    {
        despedir_oido(ctx, sesion);
    }
    Resultado::muda()
}

/// Pide al demonio, si ya está en marcha, que despida al oído de `sesion`. Sin toque o con el
/// demonio desactivado no hay oídos y no se conecta. Nunca falla ni escribe nada: el resultado se
/// descarta (una sesión sin oído es lo normal) y todo va dentro de [`TOPE_DESPEDIDA`].
fn despedir_oido(ctx: &Contexto, sesion: &str) {
    if !toque_encendido(ctx) || !permitido(ctx) {
        return;
    }
    let ctx = ctx.clone();
    let params = objeto([("session_id", Valor::Texto(sesion.to_string()))]);
    // Si vence el tope, el hilo queda abandonado y muere con el proceso del hook.
    let _ = con_limite(TOPE_DESPEDIDA, move || {
        let Ok(cliente) = conectar_sin_arrancar(&ctx) else {
            return;
        };
        let _ = cliente.llamar("oido.despedir", params, TOPE_DESPEDIDA);
        cliente.cerrar();
    });
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::config::Config;
    use crate::rutas::Rutas;

    #[test]
    fn registra_una_linea_y_siempre_sale_mudo() {
        let dir = std::env::temp_dir().join(format!("engram-session-end-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("canary.jsonl");
        // Sin demonio en esa base: la despedida no lo arranca y no cambia nada de lo observable.
        let pares = [
            ("ENGRAM_HOOK_LOG", log.to_string_lossy().into_owned()),
            (
                "MCP_MEMORY_DB",
                dir.join("memorias.db").to_string_lossy().into_owned(),
            ),
        ];
        let mut ctx = Contexto::nuevo(Config::desde_pares(pares), Rutas::desde_raiz(&dir));
        let r = ejecutar(&mut ctx, "{\"session_id\":\"S\",\"reason\":\"clear\"}");
        assert_eq!(r, Resultado::muda());
        // Entradas que no son un evento verdadero no dejan rastro.
        for entrada in ["", "0", "false", "null", "{bad"] {
            assert_eq!(ejecutar(&mut ctx, entrada), Resultado::muda());
        }
        let contenido = std::fs::read_to_string(&log).unwrap();
        assert_eq!(contenido.lines().count(), 1);
        assert!(contenido
            .contains("\"type\":\"session_end\",\"session_id\":\"S\",\"reason\":\"clear\"}"));
        // Ni el demonio ni su base aparecen: el fin de sesión no levanta nada.
        assert!(!dir.join("memorias.db").exists());
        let _ = std::fs::remove_file(&log);
        let _ = std::fs::remove_dir(&dir);
    }
}
