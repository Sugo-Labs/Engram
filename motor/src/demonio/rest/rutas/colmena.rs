//! Las rutas de la colmena: `POST /mcp/share`, `POST /mcp/unshare` y `GET /api/hive/status`.
//!
//! Compartir llama al mismo núcleo que `admin.share` ([`cambiar_visibilidad`]): la validación
//! fail-closed de ids y destino tiene un solo dueño. Diferencia con la tubería: aquí el resultado
//! va entero (`changes` y `requested`, para que el panel avise de los ids que no se tocaron).
//!
//! El estado lo compone [`estado_del_panel`] con lo que el motor sabe hoy; la identidad del nodo
//! queda dicha como pendiente de la pieza de enlace, no rellenada en silencio.

use super::{cuerpo_o_vacio, rechazo};
use crate::almacen::estadisticas::conteo_de_compartidas;
use crate::colmena::ficha::estado_del_panel;
use crate::demonio::estado::Estado;
use crate::demonio::metodos::panel::cambiar_visibilidad;
use crate::json::{objeto, Valor};
use crate::red::http::servidor::{PeticionHttp, RespuestaHttp};

use super::super::respuesta::json;

/// `destino` es `team` (compartir) o `private` (retirar): lo fija la ruta, nunca el cuerpo.
pub(super) fn cambiar(estado: &Estado, p: &PeticionHttp, destino: &str) -> RespuestaHttp {
    let cuerpo = cuerpo_o_vacio(p);
    let ids = cuerpo
        .campo("ids")
        .and_then(Valor::como_lista)
        .unwrap_or(&[]);
    match cambiar_visibilidad(&estado.base, ids, destino) {
        Ok(r) => json(
            200,
            &objeto([
                ("success", Valor::Booleano(true)),
                ("changes", Valor::Numero(r.changes as f64)),
                ("requested", Valor::Numero(r.requested as f64)),
                ("visibility", Valor::Texto(destino.to_string())),
            ]),
        ),
        Err(e) => rechazo(400, e.mensaje()),
    }
}

/// `GET /api/hive/status`: lo que la pestaña «Colmena» y el chip de la cabecera pintan. Un fallo al
/// contar (solo el almacén puede fallar) es un `500`; la falta de alta nunca lo es.
pub(super) fn estado_de_la_colmena(estado: &Estado) -> RespuestaHttp {
    match estado.base.con(|a| a.leer(conteo_de_compartidas)) {
        Ok(cuentas) => json(
            200,
            &estado_del_panel(
                &estado.opciones.config,
                &cuentas,
                &estado.colmena.identidad(),
            ),
        ),
        Err(e) => rechazo(500, &e.mensaje_cliente()),
    }
}
