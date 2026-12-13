//! Hook `SessionEnd`: telemetría del cierre de sesión (porte de `bin/hook-session-end.js`).
//!
//! Observacional y sin salida: anota el fin de sesión en el registro del canary cuando se cierra
//! la ventana, se hace `clear` o `logout`. No es fiable (el proceso puede morir sin dispararlo),
//! así que es mejor esfuerzo y la red de seguridad real es la purga de sesiones inactivas del
//! almacén. El handoff NO se guarda aquí (un hook no tiene modelo de lenguaje): lo dispara el
//! hook `Stop` al ver que el usuario se despide.
//!
//! Puerta pública: [`ejecutar`].

use super::canario::{registrar, texto_o_nulo};
use super::esqueleto::evento_crudo;
use super::{Contexto, Resultado};
use crate::compat_js::es_verdadero_js;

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
    Resultado::muda()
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
        let pares = [("ENGRAM_HOOK_LOG", log.to_string_lossy().into_owned())];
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
        let _ = std::fs::remove_file(&log);
        let _ = std::fs::remove_dir(&dir);
    }
}
