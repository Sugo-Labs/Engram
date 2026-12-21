//! Hook `PreCompact`: telemetría de la compactación e instrucciones al resumidor (porte de
//! `bin/hook-precompact.js`).
//!
//! Se dispara antes de una compactación de contexto (manual o automática) y hace dos cosas:
//! (1) GARANTIZADA: registra la compactación en el registro del canary con el disparador y el
//! tamaño estimado del transcript, SIEMPRE, porque es observacional; (2) MEJOR ESFUERZO: escribe en
//! stdout, como texto plano, lo que un resumen no puede perder. Hoy Claude Code no consume ese
//! stdout, pero es inofensivo y si una versión futura lo aprovecha ya está ahí.
//!
//! Jamás emite `decision: block`: no se quiere vetar compactaciones. Con la entrada vacía o
//! rota no hay telemetría (no hay evento) pero las instrucciones salen igual.
//!
//! Puerta pública: [`ejecutar`].

use super::canario::{registrar, texto_o_nulo};
use super::esqueleto::evento_crudo;
use super::textos_cierre::INSTRUCCIONES_COMPACTACION;
use super::{Contexto, Resultado};
use crate::compat_js::{es_verdadero_js, redondear_js};
use crate::json::Valor;
use std::path::Path;

/// Heurística bytes por token del tamaño del transcript.
const BYTES_POR_TOKEN: f64 = 4.0;

/// Tokens estimados de un transcript por su TAMAÑO en disco (bytes entre 4, redondeado como
/// `Math.round`), o `None` si la ruta no existe o no se puede leer.
///
/// Es barata a propósito (un `stat`, sin leer ni tokenizar): el dato es solo telemetría del canary
/// y nunca se muestra al modelo. El `.5` redondea hacia arriba como en JavaScript.
fn tokens_estimados(ruta: &Path) -> Option<f64> {
    let meta = std::fs::metadata(ruta).ok()?;
    // libuv informa tamaño 0 para una carpeta en Windows (el sistema de ficheros da otra cifra
    // sin significado para un transcript); en Unix ambos dan lo mismo. Se alinea con Node.
    let bytes = if cfg!(windows) && meta.is_dir() {
        0
    } else {
        meta.len()
    };
    Some(redondear_js(bytes as f64 / BYTES_POR_TOKEN))
}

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
    fn un_transcript_enorme_no_anade_texto_de_higiene() {
        let tmp =
            std::env::temp_dir().join(format!("engram-precompact-enorme-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let transcript = tmp.join("t.jsonl");
        std::fs::write(&transcript, vec![b'x'; 2_000_000]).unwrap();
        let pares = [("ENGRAM_HOOK_LOG", "off"), ("ENGRAM_SESSION_HYGIENE", "1")];
        let mut ctx = Contexto::nuevo(Config::desde_pares(pares), Rutas::desde_raiz(&tmp));
        let entrada = format!(
            "{{\"trigger\":\"auto\",\"session_id\":\"s\",\"transcript_path\":{:?}}}",
            transcript.to_string_lossy()
        );
        let r = ejecutar(&mut ctx, &entrada);
        let _ = std::fs::remove_dir_all(&tmp);
        assert_eq!(r.stdout, INSTRUCCIONES_COMPACTACION);
    }

    #[test]
    fn tokens_por_tamano_con_redondeo_de_javascript() {
        let tmp = std::env::temp_dir().join(format!("engram-tokens-{}.jsonl", std::process::id()));
        std::fs::write(&tmp, vec![b'x'; 3902]).unwrap();
        assert_eq!(tokens_estimados(&tmp), Some(976.0), "975,5 sube");
        let _ = std::fs::remove_file(&tmp);
        assert_eq!(tokens_estimados(&tmp), None);
    }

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
