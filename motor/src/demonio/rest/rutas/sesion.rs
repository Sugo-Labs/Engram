//! `POST /api/sesion`, `/api/sesion/latido` y `/api/sesion/cerrar`: la entrada y la salida del panel.
//!
//! La regla de quién puede entrar es de [`crate::demonio::accesos`]; aquí solo se comprueba la forma
//! de la petición y se traduce el resultado. El canje es la ÚNICA ruta de la API que se atiende sin
//! sesión, y por eso exige más que las demás: `Origin` presente (un navegador lo manda siempre en un
//! `POST`), `Content-Type` JSON (que un formulario de otra web no puede mandar) y un cuerpo mínimo.
//!
//! Todo vale que no abre sesión recibe la MISMA `401`, sin distinguir el motivo: decirlo ayudaría a
//! quien prueba vales ajenos. El motivo que importa al dueño queda en el registro, sin el vale.

use super::super::perimetro;
use super::super::propietario::{del_otro_extremo, Propietario};
use super::super::respuesta::json;
use super::super::sin_permiso;
use super::{cuerpo_o_vacio, rechazo};
use crate::demonio::accesos::{Canje, ClaveDeAcceso};
use crate::demonio::estado::Estado;
use crate::json::{objeto, Valor};
use crate::red::http::servidor::{ContextoConexion, MetodoHttp, PeticionHttp, RespuestaHttp};

/// Ruta del canje.
const RUTA: &str = "/api/sesion";

/// Tope del cuerpo del canje: `{"vale":"<64 dígitos>"}` ocupa 75 bytes.
const TOPE_DEL_CUERPO: usize = 512;

/// Lo que ve quien presenta un vale que no abre sesión.
const VALE_NO_SIRVE: &str = "Este enlace ya se ha usado o ha caducado. Vuelve a abrir el panel con engram panel o desde la extensión.";

/// ¿Es la petición de canje?
pub(in crate::demonio::rest) fn es_canje(p: &PeticionHttp) -> bool {
    p.metodo == MetodoHttp::Post && p.ruta == RUTA
}

/// `POST /api/sesion`, cuerpo `{"vale": "..."}`: cambia el vale por `{"sesion": "..."}`.
pub(in crate::demonio::rest) fn canjear(
    estado: &Estado,
    conexion: &ContextoConexion,
    p: &PeticionHttp,
) -> RespuestaHttp {
    // La guarda ya ha comprobado de quién es el `Origin` si viene; aquí falta que venga, y uno solo.
    let mut origenes = p.cabeceras.todas("origin");
    if !matches!((origenes.next(), origenes.next()), (Some(o), None) if !o.is_empty()) {
        return rechazo(
            403,
            "Falta la cabecera Origin: el panel se abre desde un navegador.",
        );
    }
    if !es_json(p) {
        return rechazo(415, "Se espera Content-Type: application/json.");
    }
    if p.cuerpo.len() > TOPE_DEL_CUERPO {
        return rechazo(413, "Cuerpo demasiado grande.");
    }
    let cuerpo = cuerpo_o_vacio(p);
    let Some(vale) = cuerpo
        .campo("vale")
        .and_then(Valor::como_texto)
        .and_then(ClaveDeAcceso::leer)
    else {
        return sin_permiso(VALE_NO_SIRVE);
    };
    // Antes de tocar el vale: si lo presenta otro usuario, el del dueño sigue sin gastar.
    match del_otro_extremo(conexion) {
        Propietario::Propio | Propietario::Desconocido => {}
        Propietario::Ajeno => {
            estado.log(
                "[engramd] panel: otro usuario de este equipo ha intentado abrir una sesión (rechazado)",
            );
            return sin_permiso(VALE_NO_SIRVE);
        }
    }
    match estado.accesos.canjear(&vale) {
        Ok(Canje::Abierta(clave)) => json(200, &objeto([("sesion", Valor::Texto(clave.texto()))])),
        Ok(Canje::NoVale) => sin_permiso(VALE_NO_SIRVE),
        Ok(Canje::Repetido) => {
            estado.log(
                "[engramd] panel: un enlace de apertura se ha presentado dos veces; se ha cerrado la sesión que abrió",
            );
            sin_permiso(VALE_NO_SIRVE)
        }
        Err(e) => rechazo(500, &e.to_string()),
    }
}

/// `POST /api/sesion/latido`: el usuario sigue ahí aunque no pida datos. Haber llegado hasta aquí ya
/// ha renovado la sesión.
pub(super) fn latido() -> RespuestaHttp {
    RespuestaHttp::vacia(204)
}

/// `POST /api/sesion/cerrar`: olvida la sesión que manda la petición.
pub(super) fn cerrar(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    if let Some(clave) = perimetro::clave_de_sesion(p) {
        estado.accesos.cerrar(&clave);
    }
    RespuestaHttp::vacia(204)
}

/// ¿El cuerpo se declara JSON? Se admiten parámetros (`; charset=utf-8`).
fn es_json(p: &PeticionHttp) -> bool {
    p.cabeceras.obtener("content-type").is_some_and(|t| {
        let tipo = t.split(';').next().unwrap_or_default();
        tipo.trim().eq_ignore_ascii_case("application/json")
    })
}
