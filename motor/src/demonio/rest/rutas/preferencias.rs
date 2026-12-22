//! Las rutas de preferencias del panel: `GET /mcp/get_preferences` y los tres `POST`
//! (`set_preference`, `edit_preference`, `delete_preference`).
//!
//! Son ADAPTADORES de la puerta humana (spec §7.4): el panel actúa en persona, así que cada `POST`
//! construye un plan de UNA operación y lo aplica con origen `panel` por
//! [`aplicar_en_persona`] (validación, cuentas, instantánea y revisión nueva son del dueño de
//! `almacen::preferencias`, y el espejo se regenera ahí). Aquí solo se traduce el cuerpo JSON a
//! una operación y el resultado a JSON. No hay repaso ni propuesta: quien pulsa «borrar» sobre una
//! fila que está viendo ya ha decidido.
//!
//! Se conserva el contrato de Node que el panel ya usa, incluidos sus mensajes y su rareza:
//! - guardar un texto que ya existe es idempotente (`created: false`, sin revisión nueva);
//! - editar solo cuenta lo presente y distinto del valor actual (`changed_fields`); sin cambios
//!   efectivos responde `edited: false` y no escribe;
//! - tocar algo que no es una preferencia da «Solo se pueden editar/eliminar preferencias»;
//! - las escrituras rechazadas responden `400` con `{error, isError}`.
//!
//! La comparación con el valor actual (idempotencia, `changed_fields`) es del contrato del panel,
//! no una regla del conjunto: lo que SÍ es regla (textos válidos, duplicados, tope de capa) lo
//! decide el dueño al aplicar el plan.

use super::super::respuesta::json;
use super::{cuerpo_o_vacio, rechazo};
use crate::almacen::id::IdMemoria;
use crate::almacen::preferencias::{
    leer_conjunto_fechado, nombre_visible, Conjunto, Entrada, Leccion, Motivo, Operacion, Origen,
    Plan, Resumen, Trigger,
};
use crate::compat_js::{es_entero_js, iso_desde_ms, recortar_js};
use crate::demonio::estado::Estado;
use crate::demonio::metodos::preferencias::{aplicar_en_persona, capas_a_json};
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Objeto, Valor};
use crate::red::http::servidor::{PeticionHttp, RespuestaHttp};

/// Motivo y resumen de lo que hace el panel (la revisión guarda quién y por qué).
const MOTIVO_RETOQUE: &str = "retoque hecho a mano desde el panel";
const MOTIVO_BORRADO: &str = "borrado a mano desde el panel";
const RESUMEN_ALTA: &str = "alta hecha a mano desde el panel";
const RESUMEN_RETOQUE: &str = "retoque hecho a mano desde el panel";
const RESUMEN_BORRADO: &str = "borrado a mano desde el panel";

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

/// `GET /mcp/get_preferences`: la lista ESTRUCTURADA (no el markdown de la herramienta) en el orden
/// canónico del conjunto, con la `capa` de cada preferencia (`base` para la implícita) y las
/// fechas en ISO (`null` si no hay marca), más la lista de `capas` ([`capas_a_json`]). No se arrastran campos de colmena ni de supersesión:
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
    let capas = capas_a_json(&conjunto.capas);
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
    json(
        200,
        &objeto([("preferences", Valor::Lista(lista)), ("capas", capas)]),
    )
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

/// El conjunto vigente, o la respuesta de rechazo si no se puede leer.
fn conjunto_vigente(estado: &Estado) -> Result<Conjunto, RespuestaHttp> {
    estado
        .base
        .con(|a| a.leer(crate::almacen::preferencias::leer_conjunto))
        .map_err(|e| rechazo_de_preferencia(&e.mensaje_cliente()))
}

/// La preferencia `n` del conjunto, o el «solo preferencias» de Node (`verbo`: editar/eliminar).
/// El gate vive aquí y no en el plan para conservar su mensaje: el plan diría «no es ninguna
/// preferencia del conjunto» con otra redacción.
fn exigir<'a>(c: &'a Conjunto, n: f64, verbo: &str) -> Result<&'a Entrada, RespuestaHttp> {
    IdMemoria::desde_js(n)
        .ok()
        .and_then(|id| c.entradas.iter().find(|e| e.id == id))
        .ok_or_else(|| {
            rechazo_de_preferencia(&format!(
                "Solo se pueden {verbo} preferencias (type=\"preference\")"
            ))
        })
}

/// Aplica un plan de una operación con origen `panel` sobre la revisión leída: si otra escritura
/// llegó entre medias, el dueño lo rechaza y el panel recibe el mensaje de «vuelve a leer».
fn aplicar_plan(
    estado: &Estado,
    conjunto: &Conjunto,
    operacion: Operacion,
    resumen: &str,
) -> Result<crate::almacen::preferencias::Aplicado, RespuestaHttp> {
    let plan = Plan::nuevo(vec![operacion]).map_err(de_almacen)?;
    let resumen = Resumen::nuevo(resumen).map_err(de_almacen)?;
    aplicar_en_persona(
        estado,
        &plan,
        Some(conjunto.revision),
        Origen::Panel,
        &resumen,
    )
    .map_err(de_almacen)
}

fn de_almacen(e: ErrorAlmacen) -> RespuestaHttp {
    rechazo_de_preferencia(&e.mensaje_cliente())
}

/// `trigger` como texto de un plan, con el campo en el mensaje si no vale.
fn trigger_de(t: &str) -> Result<Trigger, RespuestaHttp> {
    Trigger::nuevo(t).map_err(|d| rechazo_de_preferencia(&format!("trigger {d}")))
}

/// `lesson` como texto de un plan, con el campo en el mensaje si no vale.
fn leccion_de(t: &str) -> Result<Leccion, RespuestaHttp> {
    Leccion::nueva(t).map_err(|d| rechazo_de_preferencia(&format!("lesson {d}")))
}

/// `POST /mcp/set_preference`: crea en la capa base (`created: true`) o, si ya existe una idéntica,
/// responde con la suya sin escribir (`created: false`).
pub(super) fn guardar_preferencia(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    let cuerpo = cuerpo_o_vacio(p);
    let validados = texto_obligatorio(cuerpo.campo("trigger"), "trigger")
        .and_then(|t| texto_obligatorio(cuerpo.campo("lesson"), "lesson").map(|l| (t, l)));
    let (trigger, lesson) = match validados {
        Ok(par) => par,
        Err(m) => return rechazo_de_preferencia(&m),
    };
    let conjunto = match conjunto_vigente(estado) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let respuesta = |id: IdMemoria, creada: bool| {
        json(
            200,
            &objeto([
                ("success", Valor::Booleano(true)),
                ("id", id.a_json()),
                ("created", Valor::Booleano(creada)),
            ]),
        )
    };
    let misma = |e: &&Entrada| e.trigger == trigger && e.lesson == lesson;
    if let Some(existente) = conjunto.entradas.iter().find(misma) {
        return respuesta(existente.id, false);
    }
    let operacion = Operacion::Crear {
        capa: None,
        trigger: match trigger_de(trigger) {
            Ok(t) => t,
            Err(r) => return r,
        },
        lesson: match leccion_de(lesson) {
            Ok(l) => l,
            Err(r) => return r,
        },
        orden: None,
    };
    match aplicar_plan(estado, &conjunto, operacion, RESUMEN_ALTA) {
        Ok(a) => match a.conjunto.entradas.iter().find(misma) {
            Some(nueva) => respuesta(nueva.id, true),
            None => rechazo_de_preferencia("la preferencia nueva no aparece tras guardarla"),
        },
        Err(r) => r,
    }
}

/// Un campo propuesto por `edit_preference`: ausente no cambia; presente y distinto del actual es
/// un cambio, que debe ser texto no vacío tras recortar.
fn cambio<'a>(
    propuesto: Option<&'a Valor>,
    actual: &str,
    mensaje: &str,
) -> Result<Option<&'a str>, RespuestaHttp> {
    match propuesto {
        None => Ok(None),
        Some(Valor::Texto(t)) if t == actual => Ok(None),
        Some(Valor::Texto(t)) if !recortar_js(t).is_empty() => Ok(Some(t)),
        Some(_) => Err(rechazo_de_preferencia(mensaje)),
    }
}

/// `POST /mcp/edit_preference`: edita en su sitio (mismo id). Solo cuenta lo presente y distinto.
pub(super) fn editar_preferencia(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    let cuerpo = cuerpo_o_vacio(p);
    let id = match id_positivo(cuerpo.campo("id")) {
        Ok(n) => n,
        Err(m) => return rechazo_de_preferencia(&m),
    };
    let (trigger, lesson) = (cuerpo.campo("trigger"), cuerpo.campo("lesson"));
    if trigger.is_none() && lesson.is_none() {
        return rechazo_de_preferencia("edit: se requiere al menos trigger o lesson");
    }
    let conjunto = match conjunto_vigente(estado) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let actual = match exigir(&conjunto, id, "editar") {
        Ok(e) => e,
        Err(r) => return r,
    };
    let nuevo_t = match cambio(
        trigger,
        &actual.trigger,
        "edit: el trigger no puede quedar vacío",
    ) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let nuevo_l = match cambio(
        lesson,
        &actual.lesson,
        "edit: la lesson no puede quedar vacía",
    ) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let mut campos = Vec::new();
    if nuevo_t.is_some() {
        campos.push("trigger");
    }
    if nuevo_l.is_some() {
        campos.push("lesson");
    }
    let hubo_cambios = !campos.is_empty();
    if hubo_cambios {
        let operacion = Operacion::Retocar {
            id: actual.id,
            trigger: match nuevo_t.map(trigger_de).transpose() {
                Ok(t) => t,
                Err(r) => return r,
            },
            lesson: match nuevo_l.map(leccion_de).transpose() {
                Ok(l) => l,
                Err(r) => return r,
            },
            motivo: match Motivo::nuevo(MOTIVO_RETOQUE) {
                Ok(m) => m,
                Err(d) => return rechazo_de_preferencia(&d),
            },
        };
        if let Err(r) = aplicar_plan(estado, &conjunto, operacion, RESUMEN_RETOQUE) {
            return r;
        }
    }
    let mut o = Objeto::new();
    o.insertar("success", Valor::Booleano(true));
    o.insertar("id", Valor::Numero(id));
    o.insertar("edited", Valor::Booleano(hubo_cambios));
    o.insertar(
        "changed_fields",
        Valor::Lista(
            campos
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

/// `POST /mcp/delete_preference`: retira la preferencia (queda en el historial, restaurable) tras
/// comprobar que lo es.
pub(super) fn eliminar_preferencia(estado: &Estado, p: &PeticionHttp) -> RespuestaHttp {
    let cuerpo = cuerpo_o_vacio(p);
    let id = match id_positivo(cuerpo.campo("id")) {
        Ok(n) => n,
        Err(m) => return rechazo_de_preferencia(&m),
    };
    let conjunto = match conjunto_vigente(estado) {
        Ok(c) => c,
        Err(r) => return r,
    };
    let actual = match exigir(&conjunto, id, "eliminar") {
        Ok(e) => e,
        Err(r) => return r,
    };
    let operacion = Operacion::Retirar {
        id: actual.id,
        motivo: match Motivo::nuevo(MOTIVO_BORRADO) {
            Ok(m) => m,
            Err(d) => return rechazo_de_preferencia(&d),
        },
    };
    if let Err(r) = aplicar_plan(estado, &conjunto, operacion, RESUMEN_BORRADO) {
        return r;
    }
    json(
        200,
        &objeto([
            ("success", Valor::Booleano(true)),
            ("deleted", Valor::Booleano(true)),
        ]),
    )
}
