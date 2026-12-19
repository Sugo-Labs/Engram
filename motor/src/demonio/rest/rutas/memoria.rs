//! Las rutas del corpus que usa el panel: `GET /mcp/stats` y `GET /mcp/list_memories` (las de
//! preferencias están en [`super::preferencias`]).
//!
//! Cada una llama al núcleo que la herramienta MCP equivalente ya usa
//! ([`estadisticas_json`], [`listado`]); aquí solo se traduce
//! la consulta o el cuerpo a argumentos y el resultado a JSON. Los códigos de Node se conservan,
//! incluida su rareza: las lecturas responden `200` aunque el cuerpo sea `{error, isError}`.

use super::super::respuesta::json;

use crate::almacen::estadisticas::contar_todas_las_filas;
use crate::compat_js::analizar_entero_js;
use crate::demonio::estado::Estado;
use crate::herramientas::consulta::{estadisticas_json, listado};
use crate::json::{objeto, Objeto, Valor};
use crate::red::http::servidor::{Consulta, PeticionHttp, RespuestaHttp};

/// Un fallo de lectura con la forma que Node daba a esas rutas: `200` con `{error, isError}`.
fn lectura_fallida(mensaje: &str) -> RespuestaHttp {
    json(
        200,
        &objeto([
            ("error", Valor::Texto(mensaje.to_string())),
            ("isError", Valor::Booleano(true)),
        ]),
    )
}

/// `GET /mcp/stats[?verbose=true]`: `{stats}`.
pub(super) fn estadisticas(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    let detallado = p.consulta.obtener("verbose") == Some("true");
    match estadisticas_json(&estado.base, detallado) {
        Ok(v) => json(200, &objeto([("stats", v)])),
        Err(e) => lectura_fallida(&e.mensaje_cliente()),
    }
}

/// Los argumentos de `list_memories` a partir de la consulta (`#parseListQuery`): en HTTP todo llega
/// como texto, así que se coacciona de forma explícita y solo se fijan las claves presentes. Un
/// `limit` u `offset` no numéricos se ignoran (caen al valor por defecto del listado).
fn argumentos_de_listado(c: &Consulta) -> Valor {
    let mut o = Objeto::new();
    for clave in ["sector", "topic", "project_scope", "visibility", "type"] {
        if let Some(v) = c.obtener(clave) {
            o.insertar(clave, Valor::Texto(v.to_string()));
        }
    }
    for clave in ["limit", "offset"] {
        if let Some(v) = c.obtener(clave) {
            let n = analizar_entero_js(v);
            if n.is_finite() {
                o.insertar(clave, Valor::Numero(n));
            }
        }
    }
    for clave in ["include_superseded", "only_superseded", "verbose"] {
        if let Some(v) = c.obtener(clave) {
            o.insertar(clave, Valor::Booleano(v == "true"));
        }
    }
    Valor::Objeto(o)
}

/// `GET /mcp/list_memories`: el listado de la herramienta más `total` (todas las filas de la tabla,
/// de cualquier tipo y estado, para que el panel pagine).
pub(super) fn memorias(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    let base = match listado(&estado.base, &argumentos_de_listado(&p.consulta)) {
        Ok(Valor::Objeto(o)) => o,
        Ok(_) => return lectura_fallida("el listado no devolvió un objeto"),
        Err(mensaje) => return lectura_fallida(&mensaje),
    };
    let total = match estado.base.con(|a| a.leer(contar_todas_las_filas)) {
        Ok(n) => n,
        Err(e) => return lectura_fallida(&e.mensaje_cliente()),
    };
    let mut o = base;
    o.insertar("total", Valor::Numero(total as f64));
    json(200, &Valor::Objeto(o))
}
