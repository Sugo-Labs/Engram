//! Las rutas del corpus que usa el panel: `GET /mcp/stats`, `GET /mcp/list_memories`,
//! `GET /mcp/get_preferences` y los tres `POST` de preferencias.
//!
//! Cada una llama al núcleo que la herramienta MCP equivalente ya usa
//! ([`estadisticas_json`], [`listado`], [`guardar`], [`editar`], [`eliminar`]); aquí solo se traduce
//! la consulta o el cuerpo a argumentos y el resultado a JSON. Los códigos de Node se conservan,
//! incluida su rareza: las tres lecturas responden `200` aunque el cuerpo sea `{error, isError}`,
//! y las escrituras de preferencias responden `400`.

use super::super::respuesta::json;
use super::{cuerpo_o_vacio, rechazo};
use crate::almacen::estadisticas::contar_todas_las_filas;
use crate::almacen::preferencias::{leer_conjunto_fechado, nombre_visible, Conjunto};
use crate::almacen::IdMemoria;
use crate::compat_js::{analizar_entero_js, es_entero_js, iso_desde_ms, recortar_js};
use crate::demonio::estado::Estado;
use crate::demonio::metodos::herramienta::regenerar_espejo;
use crate::herramientas::agenda::{editar, eliminar, guardar, ErrorEdicion};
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

/// `GET /mcp/get_preferences`: la lista ESTRUCTURADA (no el markdown de la herramienta) en el orden
/// canónico del conjunto, con la `capa` de cada preferencia (`base` para la implícita) y las
/// fechas en ISO (`null` si no hay marca). No se arrastran campos de colmena ni de supersesión:
/// no aplican a una preferencia (carril PUSH, fuera del KNN).
pub(super) fn preferencias(estado: &Estado) -> RespuestaHttp {
    let (conjunto, fechas) = match estado.base.con(|a| a.leer(leer_conjunto_fechado)) {
        Ok(c) => c,
        Err(e) => return lectura_fallida(&e.mensaje_cliente()),
    };
    let iso = |ms: i64| {
        if ms == 0 {
            Valor::Nulo
        } else {
            Valor::Texto(iso_desde_ms(ms))
        }
    };
    let lista = conjunto
        .entradas
        .into_iter()
        .map(|e| {
            // Una entrada del conjunto siempre trae sus fechas (se leen juntas); sin ellas, `null`.
            let f = fechas.get(&e.id);
            objeto([
                ("id", e.id.a_json()),
                (
                    "capa",
                    Valor::Texto(nombre_visible(e.capa.as_ref()).to_owned()),
                ),
                ("trigger", Valor::Texto(e.trigger)),
                ("lesson", Valor::Texto(e.lesson)),
                (
                    "created_at_iso",
                    f.map_or(Valor::Nulo, |f| iso(f.creada_en)),
                ),
                (
                    "updated_at_iso",
                    f.map_or(Valor::Nulo, |f| iso(f.actualizada_en)),
                ),
            ])
        })
        .collect();
    json(200, &objeto([("preferences", Valor::Lista(lista))]))
}

/// `assertNonEmptyString`: texto con algo más que espacios, o el mensaje de Node.
fn texto_obligatorio<'a>(v: Option<&'a Valor>, nombre: &str) -> Result<&'a str, String> {
    match v {
        Some(Valor::Texto(t)) if !recortar_js(t).is_empty() => Ok(t),
        _ => Err(format!("{nombre} es obligatorio (string)")),
    }
}

/// `assertPositiveInt`: entero de JSON mayor o igual que 1, o el mensaje de Node.
fn id_positivo(v: Option<&Valor>) -> Result<f64, String> {
    match v {
        Some(Valor::Numero(n)) if es_entero_js(*n) && *n >= 1.0 => Ok(*n),
        _ => Err("id debe ser un entero positivo".to_string()),
    }
}

/// El rechazo de una escritura de preferencias: `400` con `{error, isError}`.
fn rechazo_de_preferencia(mensaje: &str) -> RespuestaHttp {
    rechazo(400, mensaje)
}

/// Vuelca el espejo de preferencias tras un cambio: el fichero que importa el cliente es lo que
/// entrega las preferencias, y un cambio sin volcado no llegaría a ninguna sesión.
fn volcar_espejo(estado: &Estado, conjunto: &Conjunto) {
    regenerar_espejo(estado, conjunto);
}

/// El id de la preferencia en el almacén, `None` si el número no puede ser un id.
fn id_de_preferencia(n: f64) -> Option<IdMemoria> {
    IdMemoria::desde_js(n).ok()
}

/// `POST /mcp/set_preference`: crea o actualiza (upsert por contenido; `created: false` es un
/// upsert idempotente, no un error).
pub(super) fn guardar_preferencia(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    let cuerpo = cuerpo_o_vacio(p);
    let validados = texto_obligatorio(cuerpo.campo("trigger"), "trigger")
        .and_then(|t| texto_obligatorio(cuerpo.campo("lesson"), "lesson").map(|l| (t, l)));
    let (trigger, lesson) = match validados {
        Ok(par) => par,
        Err(m) => return rechazo_de_preferencia(&m),
    };
    match guardar(&estado.base, trigger, lesson) {
        Ok(g) => {
            volcar_espejo(estado, &g.conjunto);
            json(
                200,
                &objeto([
                    ("success", Valor::Booleano(true)),
                    ("id", g.id.a_json()),
                    ("created", Valor::Booleano(g.creada)),
                ]),
            )
        }
        Err(e) => rechazo_de_preferencia(&e.mensaje_cliente()),
    }
}

/// `POST /mcp/edit_preference`: edita en su sitio (mismo id). Solo cuenta lo presente y distinto.
pub(super) fn editar_preferencia(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    let cuerpo = cuerpo_o_vacio(p);
    let id = match id_positivo(cuerpo.campo("id")) {
        Ok(n) => n,
        Err(m) => return rechazo_de_preferencia(&m),
    };
    let resultado = editar(
        &estado.base,
        id_de_preferencia(id),
        cuerpo.campo("trigger"),
        cuerpo.campo("lesson"),
    );
    let e = match resultado {
        Ok(e) => e,
        Err(ErrorEdicion::SinCampos) => {
            return rechazo_de_preferencia("edit: se requiere al menos trigger o lesson")
        }
        Err(ErrorEdicion::Almacen(e)) => return rechazo_de_preferencia(&e.mensaje_cliente()),
    };
    let hubo_cambios = e.espejo.is_some();
    if let Some(conjunto) = &e.espejo {
        volcar_espejo(estado, conjunto);
    }
    let mut o = Objeto::new();
    o.insertar("success", Valor::Booleano(true));
    o.insertar("id", Valor::Numero(id));
    o.insertar("edited", Valor::Booleano(hubo_cambios));
    o.insertar(
        "changed_fields",
        Valor::Lista(
            e.campos
                .iter()
                .map(|c| Valor::Texto((*c).to_string()))
                .collect(),
        ),
    );
    // Una preferencia no tiene vector (carril PUSH): editar jamás re-embebe.
    o.insertar("reembedded_trigger", Valor::Booleano(false));
    if !hubo_cambios {
        o.insertar("reason", Valor::Texto("sin cambios efectivos".to_string()));
    }
    json(200, &Valor::Objeto(o))
}

/// `POST /mcp/delete_preference`: borra (físico e irreversible) tras comprobar que es preferencia.
pub(super) fn eliminar_preferencia(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    let cuerpo = cuerpo_o_vacio(p);
    let id = match id_positivo(cuerpo.campo("id")) {
        Ok(n) => n,
        Err(m) => return rechazo_de_preferencia(&m),
    };
    match eliminar(&estado.base, id_de_preferencia(id)) {
        Ok((borrada, conjunto)) => {
            volcar_espejo(estado, &conjunto);
            json(
                200,
                &objeto([
                    ("success", Valor::Booleano(true)),
                    ("deleted", Valor::Booleano(borrada)),
                ]),
            )
        }
        Err(e) => rechazo_de_preferencia(&e.mensaje_cliente()),
    }
}
