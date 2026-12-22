//! Los manejadores de los métodos del protocolo, uno por módulo y por familia (ver la tabla de
//! [`super::reparto`]). Aquí solo viven los dos ayudantes que comparten.
//!
//! - `admin`: `admin.ping`, `admin.version`, `admin.reload`, `admin.shutdown`, `admin.tools`,
//!   `admin.panelVale`, el rechazo de `auth` ya autenticado y el «no disponible todavía» de los métodos con base de datos.
//! - `status`: `admin.status`.
//! - `colmena`: `admin.colmena.preguntar`, `admin.colmena.avalar` y `admin.colmena.reconectar`.
//! - `entorno`: `admin.env` y `admin.envSet`.
//! - `oido`: `oido.registrar` y `oido.despedir`.
//! - `panel`: `admin.snapshot`, `admin.list`, `admin.share`, `admin.serves` y `admin.spark`.
//! - `mapa`: `admin.grafo` y `admin.grafoEntidad`.
//! - `pendientes`: `admin.pendientes`.
//! - `preferencias`: `admin.preferenciasAplicar`, la puerta humana de las preferencias.
//! - `herramienta`: `tool.call`.
//! - `evento`: `hook.event`.

pub mod admin;
pub mod colmena;
pub mod entorno;
pub mod evento;
pub mod herramienta;
pub mod mapa;
pub mod oido;
pub mod panel;
pub mod pendientes;
pub mod preferencias;
pub mod status;

use crate::compat_js::recortar_js;
use crate::json::Valor;

/// `(typeof v === 'string' && v.trim()) ? v.trim() : null`: texto no vacío y recortado, o nada.
///
/// Es el criterio ÚNICO con el que `tool.call`, `hook.event` y `oido.registrar` limpian
/// `client_scope`, `client_id` y `client_surface`: si cada método lo saneara a su manera, el mismo
/// workspace acabaría con scopes distintos según por dónde entró.
pub(super) fn texto_recortado(v: Option<&Valor>) -> Option<String> {
    match v {
        Some(Valor::Texto(t)) => {
            let recortado = recortar_js(t);
            (!recortado.is_empty()).then(|| recortado.to_string())
        }
        _ => None,
    }
}

#[cfg(test)]
mod diferencial;
