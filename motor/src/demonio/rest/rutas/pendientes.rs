//! `GET /api/pendientes` y `POST /api/pendientes`: los pendientes del Panel.
//!
//! La lista es la de `admin.pendientes` ([`lista`]). El `POST` es la puerta de la persona: cuerpo
//! `{"accion": "hecho"|"posponer"|"descartar"|"reabrir", "id", "hasta"?, "prueba"?}`, que acaba en
//! las mismas funciones que la herramienta `pending`. Aquí solo se comprueba la forma de lo que
//! llega; qué fecha, prueba o id valen lo deciden esas funciones.

use super::super::respuesta::json;
use super::{cuerpo_o_vacio, id_positivo, rechazo};
use crate::almacen::id::IdMemoria;
use crate::almacen::pendientes::cadena::Dependiente;
use crate::almacen::pendientes::cierre::Cierre;
use crate::compat_js::{ahora_ms, es_entero_js, recortar_js, ENTERO_SEGURO_JS};
use crate::demonio::estado::Estado;
use crate::demonio::metodos::pendientes::lista;
use crate::error::ErrorAlmacen;
use crate::herramientas::agenda::pendientes::acciones;
use crate::json::{objeto, Valor};
use crate::red::http::servidor::{PeticionHttp, RespuestaHttp};

/// Quién firma lo que se hace desde el Panel.
const QUIEN: &str = "usuario";
/// Con qué se cierra si la persona no escribe nada.
const PRUEBA_POR_DEFECTO: &str = "Lo cerró el usuario en el Panel";

/// Lo que se pide, ya con la forma comprobada.
enum Accion {
    Cerrar(Cierre),
    Posponer(i64),
    Reabrir,
}

/// `GET /api/pendientes`.
pub(super) fn listar(estado: &Estado) -> RespuestaHttp {
    match lista(&estado.base, ahora_ms()) {
        Ok(v) => json(200, &v),
        Err(e) => rechazo(500, &e.mensaje_cliente()),
    }
}

fn accion_de(cuerpo: &Valor) -> Result<Accion, &'static str> {
    Ok(match cuerpo.campo("accion").and_then(Valor::como_texto) {
        Some("hecho") => Accion::Cerrar(Cierre::Hecho),
        Some("descartar") => Accion::Cerrar(Cierre::Descartado),
        Some("posponer") => match cuerpo.campo("hasta") {
            Some(Valor::Numero(n)) if es_entero_js(*n) && *n > 0.0 && *n <= ENTERO_SEGURO_JS => {
                Accion::Posponer(*n as i64)
            }
            _ => return Err("hasta debe ser una fecha en milisegundos"),
        },
        Some("reabrir") => Accion::Reabrir,
        _ => return Err("accion debe ser hecho, posponer, descartar o reabrir"),
    })
}

fn prueba_de(cuerpo: &Valor) -> Result<&str, &'static str> {
    match cuerpo.campo("prueba") {
        None | Some(Valor::Nulo) => Ok(PRUEBA_POR_DEFECTO),
        Some(Valor::Texto(t)) if recortar_js(t).is_empty() => Ok(PRUEBA_POR_DEFECTO),
        Some(Valor::Texto(t)) => Ok(t),
        Some(_) => Err("prueba debe ser un texto"),
    }
}

/// Hace la acción y devuelve el título y los que iban después.
fn ejecutar(
    estado: &Estado,
    accion: &Accion,
    id: Option<IdMemoria>,
    prueba: &str,
) -> Result<(String, Vec<Dependiente>), ErrorAlmacen> {
    match accion {
        Accion::Cerrar(como) => {
            acciones::cerrar(&estado.base, id, *como, Some(prueba), Some(QUIEN))
                .map(|c| (c.titulo, c.siguientes))
        }
        Accion::Posponer(hasta) => {
            acciones::posponer(&estado.base, id, *hasta, Some(QUIEN)).map(|(_, t)| (t, Vec::new()))
        }
        Accion::Reabrir => acciones::reabrir(
            &estado.base,
            estado.opciones.documentos.0.as_ref(),
            id,
            Some(QUIEN),
        )
        .map(|r| (r.titulo, r.siguientes)),
    }
}

/// `POST /api/pendientes`: `200` con `{success, id, titulo, siguientes: [{id, titulo}]}`, o `400`
/// con `{error, isError}` y nada cambiado.
pub(super) fn actuar(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    let cuerpo = cuerpo_o_vacio(p);
    let validado = id_positivo(cuerpo.campo("id")).and_then(|id| {
        let accion = accion_de(&cuerpo).map_err(str::to_owned)?;
        let prueba = prueba_de(&cuerpo).map_err(str::to_owned)?;
        Ok((id, accion, prueba))
    });
    let (numero, accion, prueba) = match validado {
        Ok(v) => v,
        Err(m) => return rechazo(400, &m),
    };
    // Reabrir embebe: sin la guarda, la descarga de modelos podría soltarlo a media cuenta.
    let _despacho = estado.despacho();
    let id = IdMemoria::desde_js(numero).ok();
    match ejecutar(estado, &accion, id, prueba) {
        Ok((titulo, siguientes)) => {
            estado.rearmar_toques();
            let siguientes = siguientes
                .into_iter()
                .map(|d| objeto([("id", d.id.a_json()), ("titulo", Valor::Texto(d.trigger))]))
                .collect();
            json(
                200,
                &objeto([
                    ("success", Valor::Booleano(true)),
                    ("id", Valor::Numero(numero)),
                    ("titulo", Valor::Texto(titulo)),
                    ("siguientes", Valor::Lista(siguientes)),
                ]),
            )
        }
        Err(e) => rechazo(400, &e.mensaje_cliente()),
    }
}
