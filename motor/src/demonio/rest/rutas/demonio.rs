//! `GET /api/daemon/status`: la ficha del demonio para la pestaña «Daemon» del panel.
//!
//! La misma foto que `admin.status` ([`foto`]), envuelta en `{daemon}`. A diferencia del panel
//! autónomo de Node (que respondía `{daemon: null}` sin demonio), aquí el REST vive DENTRO del
//! demonio: siempre hay foto.

use super::super::respuesta::json;
use crate::demonio::estado::Estado;
use crate::demonio::metodos::status::foto;
use crate::json::objeto;
use crate::red::http::servidor::RespuestaHttp;

pub(super) fn estado_del_demonio(estado: &Estado) -> RespuestaHttp {
    json(200, &objeto([("daemon", foto(estado))]))
}
