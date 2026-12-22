//! Métodos `admin.*` que no necesitan nada más que el estado: sondeo, versión, recarga, apagado,
//! lista de herramientas, vale de apertura del panel y el rechazo fijo de `auth` repetido. Los métodos con base de datos del
//! panel están en [`super::panel`].
//!
//! Puerta pública: [`ping`], [`version`], [`reload`], [`respuesta_reload`], [`shutdown`], [`tools`],
//! [`panel_vale`], [`ya_autenticado`], [`no_implementado`].

use crate::compat_js::{a_cadena_js, ahora_ms, es_verdadero_js};
use crate::demonio::herramientas;
use crate::demonio::reparto::{Peticion, Resultado};
use crate::demonio::PROTO;
use crate::error::ErrorTuberia;
use crate::json::{objeto, Valor};

/// `auth` con la conexión ya autenticada: la conexión sigue abierta (no es un fallo de seguridad).
///
/// # Errors
///
/// Siempre: [`ErrorTuberia::BadRequest`] (`ya autenticado`).
pub fn ya_autenticado(_p: &Peticion) -> Resultado {
    Err(ErrorTuberia::BadRequest("ya autenticado".to_string()))
}

/// `admin.ping`: `{pong: true, ts}` con la hora en milisegundos.
///
/// # Errors
///
/// Nunca falla: devuelve `Result` por la firma común de los manejadores ([`Resultado`]).
pub fn ping(_p: &Peticion) -> Resultado {
    Ok(objeto([
        ("pong", Valor::Booleano(true)),
        ("ts", Valor::Numero(ahora_ms() as f64)),
    ]))
}

/// `admin.version`: `{version, proto, node}`.
///
/// Decisión D-52: `node` lleva `rust-<versión>` porque el demonio ya no corre sobre Node. El
/// campo se conserva (en vez de retirarlo) porque la consola y la extensión lo leen como un texto
/// cualquiera; ningún cliente lo interpreta.
///
/// # Errors
///
/// Nunca falla: devuelve `Result` por la firma común de los manejadores ([`Resultado`]).
pub fn version(p: &Peticion) -> Resultado {
    let v = &p.estado.opciones.version;
    Ok(objeto([
        ("version", Valor::Texto(v.clone())),
        ("proto", Valor::Numero(PROTO as f64)),
        ("node", Valor::Texto(format!("rust-{v}"))),
    ]))
}

/// Respuesta constante de la recarga en caliente. No se porta (es propia de Node: recarga módulos
/// de JavaScript sin reiniciar): un demonio de Rust se sustituye reiniciándolo. Se contesta siempre
/// como Node con `ENGRAM_HOT_RELOAD` apagado, para que `service restart` y la tool `engram_reload`
/// no vean un error.
pub fn respuesta_reload() -> Valor {
    objeto([
        ("reloaded", Valor::Booleano(false)),
        (
            "message",
            Valor::Texto("hot-reload desactivado (ENGRAM_HOT_RELOAD)".to_string()),
        ),
    ])
}

/// `admin.reload`.
///
/// # Errors
///
/// Nunca falla: devuelve `Result` por la firma común de los manejadores ([`Resultado`]).
pub fn reload(_p: &Peticion) -> Resultado {
    Ok(respuesta_reload())
}

/// `admin.shutdown`: responde `{ok: true}` y DESPUÉS apaga (la respuesta se envía antes de que
/// empiece el cierre; el motivo viaja al registro como `admin.shutdown[:razón]`).
///
/// # Errors
///
/// Nunca falla: devuelve `Result` por la firma común de los manejadores ([`Resultado`]).
pub fn shutdown(p: &Peticion) -> Resultado {
    let razon = p.params.campo("reason").filter(|r| es_verdadero_js(r));
    let motivo = match razon {
        Some(r) => format!("admin.shutdown:{}", a_cadena_js(r)),
        None => "admin.shutdown".to_string(),
    };
    p.pedir_cierre(motivo);
    Ok(objeto([("ok", Valor::Booleano(true))]))
}

/// `admin.tools`: `{tools: [...]}` con el array de herramientas tal cual está en el fichero de datos.
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si el fichero de herramientas incrustado no tiene la forma esperada.
pub fn tools(_p: &Peticion) -> Resultado {
    let lista = herramientas::lista().map_err(|e| ErrorTuberia::Internal(e.to_string()))?;
    Ok(objeto([("tools", Valor::Lista(lista.to_vec()))]))
}

/// `admin.panelVale`: `{vale}`, un vale nuevo para abrir el panel una vez
/// ([`crate::demonio::accesos`]). Llega por la tubería, ya autenticada: quien lo pide es el dueño.
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si el panel no está en marcha o el sistema no da aleatorio. Nunca
/// `bad_request`: ese código es el del método que un demonio más antiguo no conoce, y quien llama lo
/// lee así.
pub fn panel_vale(p: &Peticion) -> Resultado {
    if p.estado.puerto_rest().is_none() {
        return Err(ErrorTuberia::Internal(
            "el panel no está en marcha".to_string(),
        ));
    }
    let vale = p
        .estado
        .accesos
        .emitir_vale()
        .map_err(|e| ErrorTuberia::Internal(e.to_string()))?;
    Ok(objeto([("vale", Valor::Texto(vale.texto()))]))
}

/// Error `not_implemented` de un método (o herramienta, o evento) pendiente de portar. UN solo
/// texto: quien lo lea sabe de un vistazo que es la señal de migración y no una avería.
pub fn no_implementado(que: &str) -> ErrorTuberia {
    ErrorTuberia::NotImplemented(format!(
        "{que}: todavía no disponible en el demonio de Rust (necesita la base de datos o los modelos)"
    ))
}
