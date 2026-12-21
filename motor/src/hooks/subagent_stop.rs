//! Hook `SubagentStop`: cierre de un subagente.
//!
//! Libera las marcas de capas de preferencias del peón (su contexto muere con él) y deja una
//! línea en el registro del canary para poder contar cierres. NO inyecta contexto: cualquier
//! texto añadido al cerrar hace que el subagente responda otra vez y esa segunda respuesta
//! sustituye a su informe. La petición de aprendizajes vive en el arranque
//! (`demonio::eventos::subagente::TEXTO_COSECHA`).
//!
//! Puerta pública: [`ejecutar`].

use super::canario::{registrar, texto_o_nulo};
use super::esqueleto::adaptador;
use super::guardas::cliente as guardas;
use super::{Contexto, Resultado};
use crate::error::ErrorHook;

/// Lógica del hook: siempre salida vacía (salvo entrada nula, que es un error de entrada).
pub fn ejecutar(ctx: &mut Contexto, crudo: &str) -> Resultado {
    adaptador("hook-subagent-stop", crudo, |entrada| {
        if entrada.es_nulo() {
            return Err(ErrorHook::EntradaNula { campo: "agent_id" });
        }
        // El demonio borra las marcas de las capas de este peón: su contexto muere con él.
        guardas::cierra_peon(ctx, entrada);
        if let Some(ruta) = ctx.registro_canary() {
            registrar(
                &ruta,
                "subagent_stop",
                vec![
                    ("session_id", texto_o_nulo(entrada, "session_id")),
                    ("agent_id", texto_o_nulo(entrada, "agent_id")),
                    ("agent_type", texto_o_nulo(entrada, "agent_type")),
                    ("stop_reason", texto_o_nulo(entrada, "stop_reason")),
                ],
            );
        }
        Ok(Resultado::vacio())
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::config::Config;
    use crate::rutas::Rutas;

    /// El cierre no añade contexto y el registro del canary no lleva `injected`.
    #[test]
    fn el_cierre_no_inyecta_y_no_registra_injected() {
        let dir = std::env::temp_dir().join(format!("engram-stop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let registro = dir.join("canary.jsonl");
        let _ = std::fs::remove_file(&registro);
        let ruta = registro.to_string_lossy().into_owned();
        let config = Config::desde_pares([("ENGRAM_HOOK_LOG", ruta.as_str())]);
        let mut ctx = Contexto::nuevo(config, Rutas::desde_raiz(dir.clone()));
        let entrada = r#"{"session_id":"S","agent_id":"A1","agent_type":"general-purpose","stop_reason":"end_turn"}"#;
        let r = ejecutar(&mut ctx, entrada);
        assert_eq!(r.stdout, Resultado::vacio().stdout, "{}", r.stdout);
        let linea = std::fs::read_to_string(&registro).unwrap();
        assert!(linea.contains("\"type\":\"subagent_stop\""), "{linea}");
        assert!(!linea.contains("injected"), "{linea}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
