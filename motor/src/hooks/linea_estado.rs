//! Línea de estado de coste de contexto de Claude Code (porte de `bin/statusline-engram.js`).
//!
//! Claude Code invoca el comando de línea de estado en cada refresco con un JSON por la entrada
//! (`{session_id, transcript_path, model, …}`) y pinta la PRIMERA línea de stdout bajo el chat.
//! Aquí se lee el transcript de la sesión y se muestra cuánto contexto lleva consumido Engram.
//!
//! INVARIANTE FAIL-SAFE: ante cualquier fallo (entrada vacía o rota, `null`, transcript ausente o
//! con un bloque `null`) no se escribe nada y el código es 0: una línea vacía antes que romper
//! el refresco del cliente. No carga `.env` ni toca la red.
//!
//! Puerta pública: [`ejecutar`].

use super::coste::{analizar_transcript, formatear_linea};
use super::Resultado;
use crate::argumentos::Gramatica;
use crate::compat_js::recortar_js;
use crate::json::{leer, Valor};

/// Declaración de la orden `statusline`: de aquí salen la lectura de argumentos y la ayuda. No
/// admite nada: Claude Code la lanza con el comando que escribió el instalador.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "statusline",
    "línea de estado de coste de contexto de Claude Code",
)
.con_detalle(
    "Lee la entrada estándar de Claude Code y escribe la línea de estado (o nada: siempre sale con 0).",
);

/// Lógica de la línea de estado sobre el texto de la entrada.
pub fn ejecutar(crudo: &str) -> Resultado {
    // `JSON.parse(raw.trim() || '{}')`: la entrada vacía es el objeto vacío (sin transcript, sin
    // línea); una entrada no vacía que no es JSON lanzaba, y eso también calla. Un `null` literal
    // lanzaba al desreferenciarlo y un valor de otro tipo no tiene ruta: `campo` da `None` en
    // ambos y la salida es la misma, muda.
    let recortado = recortar_js(crudo);
    let evento = if recortado.is_empty() {
        Valor::Nulo
    } else {
        match leer(recortado) {
            Ok(v) => v,
            Err(_) => return Resultado::muda(),
        }
    };
    let Some(ruta) = evento
        .campo("transcript_path")
        .and_then(Valor::como_texto)
        .filter(|r| !r.is_empty())
    else {
        return Resultado::muda();
    };
    let Ok(bytes) = std::fs::read(ruta) else {
        return Resultado::muda();
    };
    match analizar_transcript(&String::from_utf8_lossy(&bytes)) {
        Some(est) => Resultado {
            stdout: format!("{}\n", formatear_linea(&est)),
            ..Resultado::default()
        },
        None => Resultado::muda(),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn salidas_mudas_ante_cualquier_fallo() {
        for entrada in [
            "",
            "  ",
            "{bad",
            "null",
            "5",
            "{}",
            "{\"transcript_path\":5}",
        ] {
            assert_eq!(ejecutar(entrada), Resultado::muda(), "{entrada:?}");
        }
        let inexistente = "{\"transcript_path\":\"/no/existe/x.jsonl\"}";
        assert_eq!(ejecutar(inexistente), Resultado::muda());
    }

    #[test]
    fn un_fichero_que_no_es_transcript_da_la_linea_vacia_de_datos() {
        let ruta = std::env::temp_dir().join(format!("engram-linea-{}.txt", std::process::id()));
        std::fs::write(&ruta, "no es un transcript\n").unwrap();
        let entrada =
            crate::json::escribir(&Valor::Objeto(crate::json::Objeto::desde_pares(vec![(
                "transcript_path".to_string(),
                Valor::Texto(ruta.to_string_lossy().into_owned()),
            )])))
            .unwrap();
        let r = ejecutar(&entrada);
        let _ = std::fs::remove_file(&ruta);
        assert_eq!(r.stdout, "🧠 SLE 0 tok · 0 recalls\n");
        assert_eq!(r.codigo, 0);
    }
}
