//! El hook de turno (`runUserPromptHook`) y el de inicio de sesión (`runSessionStartHook`): los dos
//! son ORDEN de dueños que ya existen, aquí solo se componen y se pega su texto.
//!
//! Turno, en el orden de Node: línea de hora (siempre primera, arriba del bloque de Engram) ->
//! arranque de la sesión si es su primera materialización ([`super::arranque`]) -> toque en el
//! hombro (taps del genoma) -> el traspaso que no cupo en el arranque ([`super::traspaso`]) -> los
//! pendientes ([`super::pendientes`]) -> pendientes vencidas. Cada paso accesorio va aislado: su fallo se
//! anota y el turno sigue. La telemetría del canario, que embebe, no es un paso del turno: con la
//! respuesta ya compuesta se encarga a quien la hace aparte ([`super::canario_turno`]).
//!
//! Puerta pública: [`user_prompt`], [`session_start`].

use super::arranque::{arrancar, Arranque, Origen, TOPE_DE_SALIDA};
use super::canario_turno::encargar_medida;
use super::pendientes::{al_empezar_sesion as olvidar_pendientes, primer_mensaje, Hablado};
use super::traspaso;
use super::vencidas::avisos_de_vencidas;
use super::zona::linea_de_hora;
use super::{EntornoEvento, Entrada};
use crate::compat_js::{a_cadena_js, es_verdadero_js, longitud_utf16, recortar_js};
use crate::formato::agenda::TOPE_DEL_BLOQUE;
use crate::herramientas::contexto::Base;
use crate::hooks::genoma::{ruta_genoma, Genoma};
use crate::hooks::guardas::servidor::al_empezar_sesion;
use crate::hooks::taps;
use crate::json::Valor;

/// Longitud mínima (unidades UTF-16) del prompt para que el hook haga algo más que entregar lo que
/// esperaba a un mensaje ([`lo_que_esperaba`]): eso llega también si el usuario solo saluda.
const LONGITUD_MINIMA_PROMPT: usize = 5;
/// La sesión de un turno cuyo evento no dice cuál es.
pub(super) const TURNO_SIN_SESION: &str = "claude-code-default";
/// Entre los bloques del turno.
const PARRAFO: &str = "\n\n";

/// Un campo del payload como cadena si es verdadero en JS (`event.x || undefined`).
fn campo_verdadero(entrada: &Entrada<'_>, nombre: &str) -> Option<String> {
    entrada
        .campo(nombre)
        .filter(|v| es_verdadero_js(v))
        .map(a_cadena_js)
}

/// `event.session_id || sessionId || defecto`: el id del payload manda; si no, el del canal.
fn id_de_sesion(entrada: &Entrada<'_>, defecto: &str) -> String {
    campo_verdadero(entrada, "session_id")
        .or_else(|| {
            entrada
                .session_id
                .filter(|v| es_verdadero_js(v))
                .map(a_cadena_js)
        })
        .unwrap_or_else(|| defecto.to_string())
}

/// Hook de turno. Devuelve el texto a imprimir (vacío si el prompt no merece nada).
pub fn user_prompt<B: Base>(e: &EntornoEvento<'_, B>, entrada: &Entrada<'_>) -> String {
    let id = id_de_sesion(entrada, TURNO_SIN_SESION);
    let Some(prompt) = entrada.campo("prompt").and_then(Valor::como_texto) else {
        return String::new();
    };
    if longitud_utf16(recortar_js(prompt)) < LONGITUD_MINIMA_PROMPT {
        let mut salida = String::new();
        lo_que_esperaba(e, entrada, &id, prompt, &mut salida);
        return salida;
    }
    let cwd = campo_verdadero(entrada, "cwd");
    let resultado = arrancar(
        e,
        &Arranque {
            session_id: id.clone(),
            origen: Origen::Turno,
            client_id: entrada.client_id,
            client_surface: entrada.client_surface,
            boot_source: None,
            cwd: cwd.as_deref(),
            modelo: None,
            prefs_inline: false,
            incluir_reflejos: true,
        },
    );
    let mut salida = linea_de_hora(&e.zona, e.ahora);
    if resultado.exito && !resultado.texto.is_empty() {
        anadir_parrafo(&mut salida, &resultado.texto);
    }
    // El valor «por defecto» de JS solo cubre la AUSENCIA: un `session_id: null` entra como la
    // cadena «null» en la clave del cerrojo.
    let sesion_tap = entrada
        .campo("session_id")
        .map_or_else(|| "default".to_string(), a_cadena_js);
    match toque_en_el_hombro(e, &sesion_tap, entrada.client_id.unwrap_or("claude-code")) {
        Ok(tap) if !recortar_js(&tap).is_empty() => {
            if !salida.is_empty() {
                salida.push('\n');
            }
            salida.push_str(&tap);
        }
        Ok(_) => {}
        Err(m) => e.avisar(format!("[engram hook] toque UserPromptSubmit fallido: {m}")),
    }
    let sesion_texto = match entrada.campo("session_id") {
        Some(Valor::Texto(s)) => Some(s.as_str()),
        _ => None,
    };
    let hablado = lo_que_esperaba(e, entrada, &id, prompt, &mut salida);
    for linea in avisos_de_vencidas(e, sesion_texto, &hablado.dichos) {
        anadir_parrafo(&mut salida, &linea);
    }
    encargar_medida(e, prompt);
    salida
}

fn anadir_parrafo(salida: &mut String, texto: &str) {
    if texto.is_empty() {
        return;
    }
    if !salida.is_empty() {
        salida.push_str(PARRAFO);
    }
    salida.push_str(texto);
}

/// Añade a `salida` lo que esperaba a un mensaje: el traspaso, para que el modelo sepa en qué andaba, y
/// después los pendientes. Si el arranque ha viajado en este mensaje y no caben bajo el tope del
/// cliente, esperan al siguiente: recortados, el modelo leería la mitad.
fn lo_que_esperaba<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
    sesion: &str,
    prompt: &str,
    salida: &mut String,
) -> Hablado {
    let hueco =
        |s: &str| TOPE_DE_SALIDA.saturating_sub(longitud_utf16(s) + longitud_utf16(PARRAFO));
    let entregado = traspaso::entregar(e, sesion, prompt, hueco(salida));
    anadir_parrafo(salida, &entregado);
    if hueco(salida) < TOPE_DEL_BLOQUE {
        return Hablado::default();
    }
    let hablado = primer_mensaje(e, entrada);
    anadir_parrafo(salida, &hablado.texto);
    hablado
}

/// Los taps de `UserPromptSubmit` (el perfil depende del CLIENTE declarado).
fn toque_en_el_hombro<B: Base>(
    e: &EntornoEvento<'_, B>,
    sesion: &str,
    cliente: &str,
) -> Result<String, String> {
    let genoma = Genoma::cargar(&ruta_genoma(e.raiz)).map_err(|x| x.to_string())?;
    Ok(taps::decidir_en(
        &e.hooks,
        &genoma,
        "UserPromptSubmit",
        taps::Destinatario {
            sesion,
            agente: None,
        },
        "",
        cliente,
        e.ahora,
    ))
}

/// Hook de inicio de sesión: el bloque de arranque tal cual (vacío si el arranque falló).
pub fn session_start<B: Base>(e: &EntornoEvento<'_, B>, entrada: &Entrada<'_>) -> String {
    let id = id_de_sesion(entrada, "default");
    let cwd = campo_verdadero(entrada, "cwd");
    let origen = match entrada.campo("source") {
        Some(Valor::Texto(t)) => Some(t.as_str()),
        _ => None,
    };
    // Tras compactar o limpiar, el modelo ya no recuerda las capas que cargó: se borran sus marcas.
    // Un fallo no frena el arranque (se anota y se sigue).
    if let Some(aviso) = al_empezar_sesion(e.base, &id, origen) {
        e.avisar(aviso);
    }
    olvidar_pendientes(e, &id, origen);
    arrancar(
        e,
        &Arranque {
            session_id: id,
            origen: Origen::InicioDeSesion,
            client_id: entrada.client_id,
            client_surface: entrada.client_surface,
            boot_source: origen,
            cwd: cwd.as_deref(),
            modelo: None,
            prefs_inline: false,
            incluir_reflejos: true,
        },
    )
    .texto
}
