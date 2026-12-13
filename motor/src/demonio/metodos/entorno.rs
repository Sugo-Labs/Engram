//! `admin.env` y `admin.envSet`: el catálogo de variables con su estado real y su escritura.
//!
//! Delegan en `catalogo::servicio`, la misma pieza que servirá el panel: la política (secretos y
//! variables de nivel «motor» no se escriben) vive donde se escribe el fichero y no en la interfaz,
//! porque esconder un control es cosmética que se salta cualquiera que hable este protocolo.
//!
//! Traducción de errores (la del `_router` de Node): un rechazo de política con estado 403 es
//! `forbidden`; los demás rechazos de política (clave desconocida, valor fuera de rango) son
//! `bad_request`; un fallo de infraestructura (disco ilegible) es `internal`. Distinguir «no te
//! dejo» de «me he roto» permite a la interfaz enseñar el mensaje tal cual.
//!
//! El entorno que se contrasta con el `.env` es el del demonio a propósito: es el proceso que
//! gobierna el motor, así que su desfase con el fichero es exactamente el aviso de «guardado pero
//! todavía no aplicado». `admin.envSet` NO toca ese entorno: el cambio se aplica al reiniciar.
//!
//! Puerta pública: [`env()`], [`env_set`].

use crate::catalogo::servicio::{aplicar_env, listar_env};
use crate::demonio::reparto::{Peticion, Resultado};
use crate::error::{ErrorServicioEnv, ErrorTuberia};

fn traducir(e: ErrorServicioEnv) -> ErrorTuberia {
    match e {
        ErrorServicioEnv::Politica {
            mensaje,
            estado: 403,
        } => ErrorTuberia::Forbidden(mensaje),
        ErrorServicioEnv::Politica { mensaje, .. } => ErrorTuberia::BadRequest(mensaje),
        ErrorServicioEnv::Infraestructura { detalle } => ErrorTuberia::Internal(detalle),
    }
}

/// `admin.env`: `{vars, grupos, envPath}`.
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si no se puede leer el `.env`.
pub fn env(p: &Peticion) -> Resultado {
    let o = &p.estado.opciones;
    listar_env(&o.ruta_env, &o.config).map_err(traducir)
}

/// `admin.envSet`: `{success: true, var}` o el rechazo tipado.
///
/// # Errors
///
/// [`ErrorTuberia::Forbidden`] si la variable es secreta o de nivel motor;
/// [`ErrorTuberia::BadRequest`] si el valor no es válido; [`ErrorTuberia::Internal`] si no se puede
/// escribir el `.env`.
pub fn env_set(p: &Peticion) -> Resultado {
    let o = &p.estado.opciones;
    aplicar_env(&o.ruta_env, p.params, &o.config).map_err(traducir)
}
