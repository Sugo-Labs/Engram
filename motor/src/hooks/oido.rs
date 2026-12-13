//! Hook `oido`: el «oído» del toque en el hombro (evento `Stop` de Claude Code, `asyncRewake`).
//!
//! Proceso de LARGA vida (horas): se registra en el demonio como el oído de su sesión y se
//! queda conectado y dormido. Cuando el reloj del demonio decide despertar a la sesión, le
//! empuja `oido.toque`; entonces escribe el texto por stderr y sale con código 2, que es lo
//! ÚNICO que hace que Claude Code arranque un turno y muestre ese stderr al modelo.
//!
//! REGLA DE ORO: el código 2 es EXCLUSIVO del toque. Un 2 espurio despierta a la sesión sin
//! motivo y gasta cuota del usuario, así que ante cualquier error, duda o condición no
//! cumplida la salida es 0, inmediata y muda. Tampoco se escribe NUNCA por stdout.
//!
//! Condiciones para registrarse (todas, o salida 0): toque encendido (`ENGRAM_WAKE`), demonio
//! permitido (`ENGRAM_DAEMON` distinto de `0`: sin demonio no hay reloj que despierte a nadie),
//! `session_id` de texto no vacío y Claude Code con versión verificada
//! ([`CLAUDE_CODE_MIN_TOQUE`], leída del transcript porque el hook no la recibe por otra vía).
//!
//! Si la conexión se cae (el demonio se reinicia o se actualiza) reintenta conectar y
//! registrarse con espera creciente y ALEATORIZADA: sin la aleatoriedad, todos los oídos de
//! todas las ventanas reconectarían a la vez contra un demonio recién arrancado. Si al volver
//! hay un oído vivo para su sesión (`duplicado`) termina en silencio.
//!
//! Puerta pública: [`ejecutar`], [`ejecutar_con`], [`Esperas`], [`ESPERAS`].

use super::demonio::{conectar, permitido};
use super::transcript::{compara_version, version_claude_code, CLAUDE_CODE_MIN_TOQUE};
use super::{Contexto, Resultado};
use crate::cifra::bytes_aleatorios;
use crate::compat_js::recortar_js;
use crate::json::{leer, Objeto, Valor};
use crate::tuberia::{ambito_del_proceso, Aviso, Cliente, ContextoRutas, TIEMPO_LLAMADA};
use std::cmp::Ordering;
use std::path::Path;
use std::sync::mpsc::Receiver;
use std::time::Duration;

/// Espera inicial y tope entre reintentos de reconexión (la espera real es aleatoria entre la
/// mitad y el total del tope vigente).
///
/// La inicial es larga (10-20 s) A PROPÓSITO: al final de una actualización el instalador para
/// el demonio y lo relanza por el servicio del sistema; un oído que reconectase en 2 s ganaría
/// esa carrera y dejaría un demonio arrancado desde el proceso de un hook en lugar de por su
/// supervisor. Al oído no le corre prisa: un toque unos segundos tarde es irrelevante.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Esperas {
    /// Tope de la primera espera.
    pub inicial: Duration,
    /// Tope máximo al que crece (se duplica en cada vuelta fallida).
    pub maxima: Duration,
}

/// Los tiempos de producción (los mismos que `bin/hook-oido.js`).
pub const ESPERAS: Esperas = Esperas {
    inicial: Duration::from_millis(20_000),
    maxima: Duration::from_millis(60_000),
};

/// Resultado de un intento de conectar y registrarse.
enum Registro {
    /// Oído vivo: la conexión abierta mantiene vivo el proceso.
    Registrado(Box<Cliente>, Receiver<Aviso>),
    /// Ya hay un oído vivo para esta sesión.
    Duplicado,
    /// No hay demonio (ni se pudo arrancar, o no saluda bien).
    SinDemonio,
}

/// Lógica del hook con los tiempos de producción.
pub fn ejecutar(ctx: &mut Contexto, crudo: &str) -> Resultado {
    ejecutar_con(ctx, crudo, ESPERAS)
}

/// Lógica del hook con tiempos de reconexión explícitos (las pruebas los acortan).
pub fn ejecutar_con(ctx: &mut Contexto, crudo: &str, esperas: Esperas) -> Resultado {
    // Un fallo o una duda es SIEMPRE salida muda con código 0 (regla de oro).
    if !ctx.config.booleano("ENGRAM_WAKE", true) || !permitido(ctx) {
        return Resultado::muda();
    }
    let recortado = recortar_js(crudo);
    let evento = if recortado.is_empty() {
        Valor::Nulo
    } else {
        match leer(recortado) {
            Ok(e) => e,
            Err(_) => return Resultado::muda(),
        }
    };
    // Un `session_id` solo de espacios VALE (no se recorta): solo la cadena vacía se rechaza.
    let Some(sesion) = evento
        .campo("session_id")
        .and_then(Valor::como_texto)
        .filter(|s| !s.is_empty())
    else {
        return Resultado::muda();
    };
    let version = evento
        .campo("transcript_path")
        .and_then(Valor::como_texto)
        .and_then(|ruta| version_claude_code(Path::new(ruta)));
    match version {
        Some(v) if compara_version(&v, CLAUDE_CODE_MIN_TOQUE) != Ordering::Less => {}
        _ => return Resultado::muda(),
    }
    let ambito = ambito_del_proceso(&ctx.config, &ContextoRutas::del_proceso());

    let (mut cliente, mut avisos) = match conectar_y_registrar(ctx, sesion, ambito.as_deref()) {
        Ok(Registro::Registrado(c, a)) => (c, a),
        _ => return Resultado::muda(),
    };
    // Registrado: dormido y sin temporizadores hasta que llegue algo.
    loop {
        match avisos.recv() {
            Ok(Aviso::Empuje { metodo, params }) => {
                if metodo == "oido.toque" {
                    return toque(&params);
                }
            }
            // Caída no voluntaria (o canal cerrado, que es lo mismo): reconectar.
            Ok(Aviso::Caida) | Err(_) => {
                cliente.cerrar();
                match reconectar(ctx, sesion, ambito.as_deref(), esperas) {
                    Some(nuevo) => (cliente, avisos) = nuevo,
                    None => return Resultado::muda(),
                }
            }
        }
    }
}

/// Entrega del toque: el texto va por stderr con salto de línea y el código es 2. Un `texto`
/// ausente o que no es cadena entrega una línea vacía (también despierta a la sesión).
fn toque(params: &Valor) -> Resultado {
    let texto = params
        .campo("texto")
        .and_then(Valor::como_texto)
        .unwrap_or_default();
    Resultado {
        stdout: String::new(),
        stderr: format!("{texto}\n"),
        codigo: 2,
    }
}

/// Conecta (arrancando el demonio si hace falta) y registra el oído de `sesion`.
///
/// # Errors
///
/// Los de la llamada `oido.registrar`; antes de devolverlos se cierra la conexión, para no dejar
/// una conexión viva sin oído registrado detrás (el reintento abrirá otra).
fn conectar_y_registrar(
    ctx: &Contexto,
    sesion: &str,
    ambito: Option<&str>,
) -> Result<Registro, crate::error::ErrorTuberia> {
    let Ok(cliente) = conectar(ctx) else {
        return Ok(Registro::SinDemonio);
    };
    let avisos = cliente.tomar_avisos();
    let mut params = Objeto::new();
    params.insertar("session_id", Valor::Texto(sesion.to_string()));
    params.insertar(
        "client_scope",
        ambito.map_or(Valor::Nulo, |a| Valor::Texto(a.to_string())),
    );
    match cliente.llamar("oido.registrar", Valor::Objeto(params), TIEMPO_LLAMADA) {
        Ok(r) if r.campo("estado").and_then(Valor::como_texto) == Some("registrado") => {
            match avisos {
                Some(a) => Ok(Registro::Registrado(Box::new(cliente), a)),
                // Imposible (el canal solo se toma una vez y es esta la única toma), pero sin
                // canal no hay oído que valga: se cierra y se trata como «sin demonio».
                None => {
                    cliente.cerrar();
                    Ok(Registro::SinDemonio)
                }
            }
        }
        Ok(_) => {
            cliente.cerrar();
            Ok(Registro::Duplicado)
        }
        Err(e) => {
            cliente.cerrar();
            Err(e)
        }
    }
}

/// Espera aleatoria entre la mitad y el total de `tope`.
fn espera_aleatoria(tope: Duration) -> Duration {
    // Un fallo del generador del sistema (imposible en la práctica) degrada a la mitad: la
    // aleatoriedad solo sirve para desincronizar, no para la seguridad.
    let fraccion = bytes_aleatorios(4)
        .ok()
        .and_then(|b| b.first_chunk::<4>().copied())
        .map(|b| f64::from(u32::from_le_bytes(b)) / f64::from(u32::MAX))
        .unwrap_or(0.0);
    tope.mul_f64(0.5 + 0.5 * fraccion)
}

/// Reintenta conectar y registrarse hasta lograrlo. `None` si al volver hay un oído vivo para la
/// sesión (`duplicado`): se termina en silencio. Nunca devuelve por error: un demonio aún no
/// listo o una conexión rota son «otra vuelta» con el doble de tope, hasta `esperas.maxima`.
fn reconectar(
    ctx: &Contexto,
    sesion: &str,
    ambito: Option<&str>,
    esperas: Esperas,
) -> Option<(Box<Cliente>, Receiver<Aviso>)> {
    let mut tope = esperas.inicial;
    loop {
        std::thread::sleep(espera_aleatoria(tope));
        match conectar_y_registrar(ctx, sesion, ambito) {
            Ok(Registro::Duplicado) => return None,
            Ok(Registro::Registrado(c, a)) => return Some((c, a)),
            Ok(Registro::SinDemonio) | Err(_) => {}
        }
        tope = (tope * 2).min(esperas.maxima);
    }
}
