//! Hook `StopFailure` (matcher `rate_limit`): programa el despertar del «toque en el hombro».
//!
//! Cuando una sesión se corta por el límite de uso, programa en el reloj del demonio su
//! despertar para cuando el límite se reponga. La hora de reposición NO llega por la entrada:
//! Claude Code la deja en el transcript (`apiErrorParams.rate_limit_info.resetsAt`). Claude
//! Code ignora la salida y el código de este hook, así que TODO fallo o duda es salida muda
//! con código 0 (ni siquiera el aviso de demonio inalcanzable: no hay a quién avisar).
//!
//! Sin demonio no hay reloj: Node caía a un «directo» que era una no-operación a propósito
//! (programar sin reloj no despertaría a nadie); ahora es simplemente no hacer nada.
//!
//! Puerta pública: [`ejecutar`].

use super::demonio::{con_limite, pedir_hook, Peticion};
use super::rele::tope_bajo_el_host;
use super::transcript::reposicion_limite;
use super::{Contexto, Resultado};
use crate::compat_js::{ahora_ms, es_verdadero_js, recortar_js};
use crate::instalador::hooks_claude::timeout_de;
use crate::json::{leer, Objeto, Valor};
use crate::tuberia::{ambito_del_proceso, ContextoRutas};
use std::path::Path;
use std::time::Duration;

/// Tope interno del hook: el timeout cableado para su guion menos el margen común (único dueño:
/// `tope_bajo_el_host`).
fn limite() -> Duration {
    tope_bajo_el_host(timeout_de("hook-stopfailure.js"))
}
/// Solo un límite anotado en los últimos minutos es el que acaba de cortar esta sesión.
const FRESCURA_MS: i64 = 2 * 60 * 1000;
/// Claude Code puede escribir la entrada del error antes o después de lanzar el hook: se
/// reintenta la lectura.
const LECTURAS: usize = 3;
/// Espera entre lecturas del transcript.
const ENTRE_LECTURAS: Duration = Duration::from_millis(500);

/// Lógica del hook.
pub fn ejecutar(ctx: &mut Contexto, crudo: &str) -> Resultado {
    let ctx = ctx.clone();
    let crudo = crudo.to_string();
    con_limite(limite(), move || servir(&ctx, &crudo)).unwrap_or_default()
}

/// Campo de la entrada si es texto; cualquier otro tipo cuenta como cadena vacía (`typeof x === 'string' ? x : ''`).
fn texto_de<'a>(evento: &'a Valor, campo: &str) -> &'a str {
    evento
        .campo(campo)
        .and_then(Valor::como_texto)
        .unwrap_or_default()
}

fn servir(ctx: &Contexto, crudo: &str) -> Resultado {
    // Los dos interruptores del toque (por defecto encendidos): cualquiera apagado = mudo.
    if !ctx.config.booleano("ENGRAM_WAKE", true)
        || !ctx.config.booleano("ENGRAM_WAKE_ON_LIMIT", true)
    {
        return Resultado::muda();
    }
    // `JSON.parse` de la entrada YA recortada con el `trim` de JS (admite NBSP alrededor).
    let recortado = recortar_js(crudo);
    let evento = if recortado.is_empty() {
        Valor::Nulo
    } else {
        match leer(recortado) {
            Ok(e) => e,
            Err(_) => return Resultado::muda(),
        }
    };
    // Defensa además del matcher del cableado: cualquier otro fallo no es un límite de uso.
    if let Some(error) = evento.campo("error").filter(|e| es_verdadero_js(e)) {
        if error.como_texto() != Some("rate_limit") {
            return Resultado::muda();
        }
    }
    let (sesion, transcript) = (
        texto_de(&evento, "session_id"),
        texto_de(&evento, "transcript_path"),
    );
    if sesion.is_empty() || transcript.is_empty() {
        return Resultado::muda();
    }

    let mut reposicion = None;
    for i in 0..LECTURAS {
        if i > 0 {
            std::thread::sleep(ENTRE_LECTURAS);
        }
        reposicion = reposicion_limite(Path::new(transcript), ahora_ms(), FRESCURA_MS);
        if reposicion.is_some() {
            break;
        }
    }
    let Some(reposicion) = reposicion else {
        return Resultado::muda();
    };

    let payload = Valor::Objeto(Objeto::desde_pares(vec![(
        "resetsAtMs".to_string(),
        Valor::Numero(reposicion),
    )]));
    let sesion = Valor::Texto(sesion.to_string());
    let ambito = ambito_del_proceso(&ctx.config, &ContextoRutas::del_proceso());
    // La respuesta se ignora: el efecto está en el reloj del demonio.
    let _ = pedir_hook(
        ctx,
        &Peticion {
            hook: "toque-limite",
            payload: &payload,
            sesion: Some(&sesion),
            cliente_id: Some("claude-code"),
            superficie: None,
            ambito: Some(ambito.as_deref()),
        },
    );
    Resultado::muda()
}
