//! `GET /api/env` y `PUT /api/env`: la pestaña de configuración.
//!
//! Llama al servicio del catálogo ([`listar_env`], [`aplicar_env`]), el mismo que `admin.env` y
//! `admin.envSet`: la política (clave desconocida, secreto, nivel «motor», valor fuera de rango)
//! vive donde se escribe el fichero y no aquí. Este módulo solo traduce el rechazo a código HTTP:
//! `400`/`403` de política y `500` de disco, con el `status` también dentro del cuerpo (lo lee la
//! interfaz).

use super::super::respuesta::json;
use super::{cuerpo_o_vacio, rechazo};
use crate::catalogo::servicio::{aplicar_env, listar_env};
use crate::demonio::estado::Estado;
use crate::error::ErrorServicioEnv;
use crate::json::{objeto, Valor};
use crate::red::http::servidor::{PeticionHttp, RespuestaHttp};

/// `GET /api/env`: el estado real de cada variable. Un fallo (disco ilegible) es un `500`.
pub(super) fn leer(estado: &Estado) -> RespuestaHttp {
    let o = &estado.opciones;
    match listar_env(&o.ruta_env, &o.config) {
        Ok(v) => json(200, &v),
        Err(e) => rechazo(500, &e.to_string()),
    }
}

/// `PUT /api/env`: fija (o, con `value: null`, retira) una variable del `.env`.
pub(super) fn escribir(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    let o = &estado.opciones;
    match aplicar_env(&o.ruta_env, &cuerpo_o_vacio(p), &o.config) {
        Ok(v) => json(200, &v),
        Err(e) => {
            let codigo = match &e {
                ErrorServicioEnv::Politica { estado, .. } => *estado,
                ErrorServicioEnv::Infraestructura { .. } => 500,
            };
            json(
                codigo,
                &objeto([
                    ("error", Valor::Texto(e.to_string())),
                    ("isError", Valor::Booleano(true)),
                    ("status", Valor::Numero(f64::from(codigo))),
                ]),
            )
        }
    }
}
