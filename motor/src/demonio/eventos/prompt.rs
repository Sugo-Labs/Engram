//! El hook de turno (`runUserPromptHook`) y el de inicio de sesión (`runSessionStartHook`): los dos
//! son ORDEN de dueños que ya existen, aquí solo se componen y se pega su texto.
//!
//! Turno, en el orden de Node: línea de hora (siempre primera, arriba del bloque de Engram) ->
//! arranque de la sesión si es su primera materialización ([`super::arranque`]) -> toque en el
//! hombro (taps del genoma) -> telemetría del canario (embebe) -> higiene de sesión -> pendientes
//! vencidas. Cada paso accesorio va aislado: su fallo se anota y el turno sigue.
//!
//! Puerta pública: [`user_prompt`], [`session_start`].

use super::arranque::{arrancar, Arranque, Origen};
use super::canario_turno::registrar_turno;
use super::vencidas::avisos_de_vencidas;
use super::zona::linea_de_hora;
use super::{EntornoEvento, Entrada};
use crate::compat_js::{a_cadena_js, es_verdadero_js, longitud_utf16, recortar_js};
use crate::herramientas::contexto::Base;
use crate::hooks::canario::anexar;
use crate::hooks::genoma::{ruta_genoma, Genoma};
use crate::hooks::guardas::servidor::al_empezar_sesion;
use crate::hooks::{higiene, taps};
use crate::json::Valor;
use std::path::Path;

/// Longitud mínima (unidades UTF-16) del prompt para que el hook haga algo. Dueño único del
/// umbral: lo usa también la decisión de despachar el evento sin abrir nada.
pub const LONGITUD_MINIMA_PROMPT: usize = 5;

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
    let prompt = match entrada.campo("prompt") {
        Some(Valor::Texto(t)) if longitud_utf16(recortar_js(t)) >= LONGITUD_MINIMA_PROMPT => t,
        _ => return String::new(),
    };
    let id = id_de_sesion(entrada, "claude-code-default");
    let cwd = campo_verdadero(entrada, "cwd");
    let resultado = arrancar(
        e,
        &Arranque {
            session_id: id,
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
        salida.push_str("\n\n");
        salida.push_str(&resultado.texto);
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
    registrar_turno(e, prompt);
    higiene_de_sesion(e, entrada, &mut salida);
    let sesion_texto = match entrada.campo("session_id") {
        Some(Valor::Texto(s)) => Some(s.as_str()),
        _ => None,
    };
    for linea in avisos_de_vencidas(e, sesion_texto) {
        if !salida.is_empty() {
            salida.push_str("\n\n");
        }
        salida.push_str(&linea);
    }
    salida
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
        sesion,
        "",
        cliente,
        e.ahora,
    ))
}

/// Higiene de sesión: avisa del tamaño del contexto y deja su evento en el registro del canario.
fn higiene_de_sesion<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
    salida: &mut String,
) {
    let transcript = match entrada.campo("transcript_path") {
        Some(Valor::Texto(t)) if !t.is_empty() => Some(Path::new(t.as_str())),
        _ => None,
    };
    let sesion = match entrada.campo("session_id") {
        Some(Valor::Texto(s)) => Some(s.as_str()),
        _ => None,
    };
    let c = higiene::comprobar(&e.hooks, transcript, sesion);
    if let Some(aviso) = c.aviso {
        if !salida.is_empty() {
            salida.push_str("\n\n");
        }
        salida.push_str(&aviso);
    }
    if let (Some(Valor::Objeto(evento)), Some(ruta)) = (c.evento, e.hooks.registro_canary()) {
        anexar(&ruta, evento);
    }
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
