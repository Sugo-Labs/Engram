//! `GET /mcp/health` y `GET /api/doctor`.
//!
//! `/mcp/health`: el pulso del demonio y, con `?verbose=true`, el autodiagnóstico completo.
//!
//! Sin `verbose` es solo liveness (`{status:"ok", timestamp}`) y NO toca la base: un ping barato
//! que un supervisor puede lanzar cada segundo. Con `verbose` fusiona el informe de
//! [`informe`] (el de la herramienta `health`), conservando `status:"ok"`: el diagnóstico es
//! aditivo y nunca tumba el liveness.

use super::super::doctor::ServicioDoctor;
use super::super::respuesta::json;
use super::rechazo;
use crate::compat_js::{ahora_ms, iso_desde_ms};
use crate::demonio::estado::Estado;
use crate::demonio::metodos::herramienta::mundo_de_salud;
use crate::herramientas::consulta::informe;
use crate::json::{objeto, Objeto, Valor};
use crate::red::http::servidor::{PeticionHttp, RespuestaHttp};

pub(super) fn salud(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    let ahora = ahora_ms();
    let mut o = Objeto::new();
    o.insertar("status", Valor::Texto("ok".to_string()));
    o.insertar("timestamp", Valor::Texto(iso_desde_ms(ahora)));
    // Solo el literal `true` activa el modo completo, como la ruta de Node.
    if p.consulta.obtener("verbose") == Some("true") {
        let mundo = mundo_de_salud(&estado.opciones);
        if let Valor::Objeto(extra) = informe(&estado.base, &mundo, ahora).a_json() {
            for (clave, valor) in extra.iter() {
                o.insertar(clave, valor.clone());
            }
        }
    }
    json(200, &Valor::Objeto(o))
}

/// `GET /api/doctor`: `{doctor, cached}` o `500` con `{error, isError}`.
pub(super) fn doctor(servicio: &ServicioDoctor) -> RespuestaHttp {
    match servicio.consultar() {
        Ok((doctor, cacheado)) => json(
            200,
            &objeto([("doctor", doctor), ("cached", Valor::Booleano(cacheado))]),
        ),
        Err(e) => rechazo(500, &e),
    }
}
