//! Hook `PreCompact`: telemetría de la compactación e instrucciones al resumidor (porte de
//! `bin/hook-precompact.js`).
//!
//! Se dispara antes de una compactación de contexto (manual o automática) y hace dos cosas:
//! (1) GARANTIZADA: registra la compactación en el registro del canary con el disparador y el
//! tamaño estimado del transcript (el dato que calibra los umbrales de la higiene), SIEMPRE,
//! aunque la higiene esté apagada porque es observacional; (2) MEJOR ESFUERZO: escribe en
//! stdout, como texto plano, lo que un resumen no puede perder. Hoy Claude Code no consume ese
//! stdout, pero es inofensivo y si una versión futura lo aprovecha ya está ahí.
//!
//! Jamás emite `decision: block`: no se quiere vetar compactaciones. Con la entrada vacía o
//! rota no hay telemetría (no hay evento) pero las instrucciones salen igual.
//!
//! Puerta pública: [`ejecutar`].

use super::canario::{registrar, texto_o_nulo};
use super::esqueleto::evento_crudo;
use super::higiene::tokens_estimados;
use super::textos_cierre::INSTRUCCIONES_COMPACTACION;
use super::{Contexto, Resultado};
use crate::compat_js::es_verdadero_js;
use crate::json::Valor;
use std::path::Path;

/// Lógica del hook.
pub fn ejecutar(ctx: &mut Contexto, crudo: &str) -> Resultado {
    let evento = evento_crudo(crudo);
    // `logPath && event`: un `null`, `0`, `false` o `""` no registran (un objeto, lista, número
    // distinto de cero o cadena no vacía sí).
    if es_verdadero_js(&evento) {
        if let Some(ruta) = ctx.registro_canary() {
            // Un `transcript_path` que no es texto equivale a un `statSync` que lanza: `null`.
            let tokens = evento
                .campo("transcript_path")
                .and_then(Valor::como_texto)
                .and_then(|r| tokens_estimados(Path::new(r)))
                .map_or(Valor::Nulo, Valor::Numero);
            registrar(
                &ruta,
                "precompact",
                vec![
                    ("session_id", texto_o_nulo(&evento, "session_id")),
                    ("trigger", texto_o_nulo(&evento, "trigger")),
                    ("tokens_est", tokens),
                ],
            );
        }
    }
    Resultado {
        stdout: INSTRUCCIONES_COMPACTACION.to_string(),
        ..Resultado::default()
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::config::Config;
    use crate::rutas::Rutas;

    #[test]
    fn las_instrucciones_salen_aunque_no_haya_evento_ni_registro() {
        let tmp = std::env::temp_dir();
        let pares = [("ENGRAM_HOOK_LOG", "off")];
        let mut ctx = Contexto::nuevo(Config::desde_pares(pares), Rutas::desde_raiz(&tmp));
        for entrada in ["", "{bad", "null", "{\"trigger\":\"auto\"}"] {
            let r = ejecutar(&mut ctx, entrada);
            assert_eq!(r.stdout, INSTRUCCIONES_COMPACTACION, "{entrada:?}");
            assert_eq!((r.stderr.as_str(), r.codigo), ("", 0));
        }
    }
}
