//! `POST /api/mapa` y `POST /api/mapa/entidad`: el mapa del corpus para la vista del panel.
//!
//! Solo traducen: el cuerpo se lee como lo leen el resto de rutas ([`cuerpo_o_vacio`]) y se
//! entrega a los mismos núcleos que `admin.grafo` y `admin.grafoEntidad` (los comparten por
//! construcción: no hay conversión ni cálculo propio aquí, así que las dos superficies no pueden
//! divergir). Son `POST` porque la primera puede guardar posiciones y porque las carpetas abiertas
//! no deben viajar en la dirección. Sin gemelo en Node: no entran en la prueba diferencial.

use super::super::respuesta::json;
use super::{cuerpo_o_vacio, rechazo};
use crate::demonio::estado::Estado;
use crate::demonio::metodos::mapa::{entidad_del_corpus, mapa_del_corpus};
use crate::demonio::reparto::Resultado;
use crate::red::http::servidor::{PeticionHttp, RespuestaHttp};

/// `POST /api/mapa`, cuerpo `{"carpetas": [...]}` opcional: lo mismo que `admin.grafo`.
pub(super) fn mapa(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    traducir(mapa_del_corpus(
        &estado.base,
        &cuerpo_o_vacio(p),
        &estado.opciones.config,
    ))
}

/// `POST /api/mapa/entidad`, cuerpo `{"revision": "..."}`: lo mismo que `admin.grafoEntidad`,
/// incluido `{"caducado": true}` si la revisión ya no es la vigente.
pub(super) fn entidad(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    traducir(entidad_del_corpus(&estado.base, &cuerpo_o_vacio(p)))
}

/// El resultado del núcleo como respuesta HTTP: `200` con su JSON, o `500` con el mensaje del
/// error (el mapa solo falla por lectura del almacén o un grafo no colocable: nunca por culpa del
/// cuerpo, que se sanea).
fn traducir(resultado: Resultado) -> RespuestaHttp {
    match resultado {
        Ok(v) => json(200, &v),
        Err(e) => rechazo(500, e.mensaje()),
    }
}
