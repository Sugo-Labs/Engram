//! `pending`: memoria prospectiva (`handlePending` de Node y la clase `Pending` de `src/pending.js`).
//!
//! Una intención diferida («luego/mañana haz Y») con su pista: por EVENTO (aflora por similitud
//! del trigger, que se embebe) o por HORA (`due_at`, y opcionalmente despierta la sesión con
//! `wake`). Muere por `done`/`cancel`, nunca por tiempo. Las reglas de dominio (longitudes, pareja
//! `cue_kind`/`due_at`, despertar solo con hora, deduplicado) son del almacén
//! ([`crate::almacen::pendientes`]); el texto, de [`crate::formato::agenda`]. Aquí solo se despacha
//! la sub-operación y se convierten los argumentos con la semántica de Node.
//!
//! Tras cada cambio se pide rearmar el reloj de toques (`Efectos::rearmar_reloj`): la próxima hora
//! de despertar puede haber cambiado.
//!
//! Conversión de argumentos (la de Node, observable en los mensajes):
//! - `cue_kind`: `?? 'event'` en `add`; un no-texto llega al almacén como valor inválido y da su
//!   mensaje («cueKind debe ser…»).
//! - `due_at`: entero > 0 seguro para JS (≤ 2^53 − 1) o «presente pero inválido», que el almacén
//!   rechaza con su mensaje. Divergencia DH-3: Node aceptaba enteros más allá de 2^53 − 1.
//! - `action`/`detail`: en `add`, un `action` que no es texto da el mensaje del almacén y un
//!   `detail` que no es texto se ignora (como en Node); en `edit`, otro tipo es DH-1.
//! - `id`: [`id_obligatorio`].
//!
//! Respuesta (H1): `add` termina con la línea «📝 Detalle: …» y `edit` lleva `detail` en su JSON, con
//! lo que QUEDÓ guardado (releído en la misma escritura; `null`/sin línea si no hay detalle propio),
//! para que un detalle perdido o recortado se vea en el momento. Es divergencia deliberada con Node
//! (ver `diferencial::sin_detalle_guardado`).
//!
//! Embeber: en `add` el trigger se embebe ANTES de validar (orden de Node); en `edit`, solo si el
//! trigger cambia y antes de escribir (DA-4: Node escribía la fila y embebía después).
//!
//! Puerta pública: [`pending`].

use super::super::argumentos::{debe_ser_numero, debe_ser_texto, id_obligatorio, IdObligatorio};
use super::super::contexto::{Base, Contexto};
use super::super::respuesta::Respuesta;
use crate::almacen::memorias::{borrar, por_id_ligera};
use crate::almacen::modelo::{Pendiente, TIPO_PENDIENTE};
use crate::almacen::pendientes::{
    actualizar_pendiente, insertar_pendiente, listar_pendientes, CambiosPendiente, NuevaPendiente,
};
use crate::almacen::{IdMemoria, Lectura};
use crate::compat_js::{a_cadena_js, fecha_corta_local, ENTERO_SEGURO_JS};
use crate::error::ErrorAlmacen;
use crate::formato::agenda::{indice_de_ambitos, otros_ambitos, render_pendientes};
use crate::json::{objeto, Valor};

/// Mensaje de Node cuando una fecha cae fuera del rango de JS (`RangeError`).
const FECHA_INVALIDA: &str = "Invalid time value";

/// `pending`. Nunca lanza.
pub fn pending<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let op = args.campo("op");
    match op.and_then(Valor::como_texto) {
        Some("add") => add(cx, args),
        Some("list") => list(cx, args),
        Some("edit") => edit(cx, args),
        Some("done") => cerrar(cx, args, "done"),
        Some("cancel") => cerrar(cx, args, "cancel"),
        _ => Respuesta::Error(format!(
            "pending: op desconocida «{}» (usa add|list|edit|done|cancel)",
            op.map_or_else(|| "undefined".to_string(), a_cadena_js)
        )),
    }
}

/// `due_at` presente: un entero > 0 que JS representa exacto, o un valor que el almacén rechaza
/// (0 no pasa su `> 0`, y con cue `event` cualquier valor presente es «no admite due_at»).
fn plazo(v: &Valor) -> i64 {
    match v {
        Valor::Numero(x) if *x > 0.0 && x.fract() == 0.0 && *x <= ENTERO_SEGURO_JS => *x as i64,
        _ => 0,
    }
}

/// El `cue_kind` dado: un no-texto es inválido para el almacén (su mensaje no cita el valor).
fn cue_dado(v: &Valor) -> &str {
    v.como_texto().unwrap_or("")
}

/// `add`: crea (o toca, si ya existe idéntica) una pendiente.
fn add<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let fallo = |m: &str| Respuesta::Error(format!("pending add: {m}"));
    let trigger = match args.campo("action") {
        None => return Respuesta::Error("pending add: `action` es obligatorio".to_string()),
        Some(v) if !crate::compat_js::es_verdadero_js(v) => {
            return Respuesta::Error("pending add: `action` es obligatorio".to_string())
        }
        Some(Valor::Texto(t)) => t.as_str(),
        // Un no-texto llega vacío al almacén, que da el mensaje de Node («trigger es obligatorio»).
        Some(_) => "",
    };
    let detalle = args.campo("detail").and_then(Valor::como_texto);
    let cue = match args.campo("cue_kind") {
        None | Some(Valor::Nulo) => "event",
        Some(v) => cue_dado(v),
    };
    let due = args.campo("due_at").filter(|v| !v.es_nulo()).map(plazo);
    let wake = args.campo("wake") == Some(&Valor::Booleano(true));
    let scope = cx.ambito.scope_de_llamada(args.campo("project_scope"), || {
        cx.entorno.ambito_local.clone()
    });
    let vector = match cx.documentos.vector_de_documento(trigger) {
        Ok(v) => v,
        Err(e) => return fallo(&e.to_string()),
    };
    let nueva = NuevaPendiente {
        trigger,
        lesson: detalle,
        cue_kind: cue,
        due_at: due,
        project_scope: scope.as_deref(),
        wake_origin: wake.then_some("usuario"),
        vector: &vector,
        ..Default::default()
    };
    // El detalle se relee en la misma escritura: lo que se enseña es lo que quedó guardado (el
    // almacén recorta, o lo sustituye por el trigger si venía en blanco), no lo que se mandó.
    let (r, guardado) = match cx.base.con(|a| {
        a.escribir(|t| {
            let r = insertar_pendiente(t, &nueva)?;
            let guardado = detalle_guardado(&t.lectura(), r.id)?;
            Ok((r, guardado))
        })
    }) {
        Ok(r) => r,
        Err(e) => return fallo(&e.mensaje_cliente()),
    };
    cx.efectos.rearmar_reloj = true;
    let verbo = if r.creada {
        "creada"
    } else {
        "ya existía (no se duplica)"
    };
    let plazo_txt = if cue == "time" {
        // El almacén solo acepta `time` con `due_at` dentro del rango de fechas de JS: el `None` es defensivo (la alta ya se habría rechazado antes de escribir).
        match due.and_then(|d| fecha_corta_local(d, cx.entorno.zona)) {
            Some(f) => format!("\n⏰ Vence: {f} (cue time)"),
            None => return fallo(FECHA_INVALIDA),
        }
    } else {
        "\n🔔 Cue: event (aflora por contexto)".to_string()
    };
    let despierta = if wake {
        "\n⏰ Despertará la sesión a su hora"
    } else {
        ""
    };
    // Causa raíz de H1: un detalle mal nombrado se perdía sin que la respuesta lo delatara. Mostrar
    // el guardado hace visible, de un vistazo, lo que de verdad quedó.
    let detalle_txt = guardado.map_or_else(String::new, |d| format!("\n📝 Detalle: {d}"));
    Respuesta::Texto(format!(
        "📋 Pendiente #{} {verbo}.\n\n🎯 {trigger}{plazo_txt}{despierta}{detalle_txt}",
        r.id
    ))
}

/// El detalle propio de una pendiente: su `lesson` guardada si no es el trigger (sin detalle el
/// almacén guarda el trigger en su lugar, y repetirlo no enseña nada).
fn detalle_guardado(l: &Lectura<'_>, id: IdMemoria) -> Result<Option<String>, ErrorAlmacen> {
    Ok(por_id_ligera(l, id)?
        .filter(|m| m.lesson != m.trigger)
        .map(|m| m.lesson))
}

/// Lo que encontró `list`: las del ámbito (y globales) o, si no hay, todas las vivas.
enum Listado {
    Propias(Vec<Pendiente>),
    Todas(Vec<Pendiente>),
}

/// `list`: las del ámbito y las globales; si no hay ninguna, el índice de otros proyectos.
fn list<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let fallo = |m: &str| Respuesta::Error(format!("pending list: {m}"));
    let scope = cx.ambito.scope_de_llamada(args.campo("project_scope"), || {
        cx.entorno.ambito_local.clone()
    });
    let ahora = cx.ahora;
    let listado = cx.base.con(|a| {
        a.leer(|l| {
            let propias = listar_pendientes(l, scope.as_deref(), ahora)?;
            if propias.is_empty() {
                Ok(Listado::Todas(listar_pendientes(l, None, ahora)?))
            } else {
                Ok(Listado::Propias(propias))
            }
        })
    });
    let todas = match listado {
        Ok(Listado::Propias(filas)) => return Respuesta::Texto(render_pendientes(&filas, ahora)),
        Ok(Listado::Todas(filas)) => filas,
        Err(e) => return fallo(&e.mensaje_cliente()),
    };
    let otros = otros_ambitos(&todas, scope.as_deref());
    if otros.is_empty() {
        return Respuesta::Texto("📋 No hay acciones pendientes.".to_string());
    }
    let total: usize = otros.iter().map(|g| g.cuenta).sum();
    let Some(indice) = indice_de_ambitos(&otros, cx.entorno.zona) else {
        return fallo(FECHA_INVALIDA);
    };
    Respuesta::Texto(format!(
        "📋 No hay acciones pendientes en este proyecto.\n\n🗂 Pendientes vivas en OTROS proyectos ({total}):\n{indice}\n\n*si buscas una de estas, repite `pending list` con su `project_scope`*"
    ))
}

/// Mensaje de `#requireProspective`.
fn no_es_pendiente() -> ErrorAlmacen {
    ErrorAlmacen::regla("Solo se pueden gestionar acciones pendientes (type=\"prospective\")")
}

/// `#requireProspective`: la fila si es una pendiente; si no, el error de Node.
fn exigir_pendiente(
    l: &Lectura<'_>,
    id: Option<IdMemoria>,
) -> Result<(IdMemoria, String), ErrorAlmacen> {
    let Some(id) = id else {
        return Err(no_es_pendiente());
    };
    match por_id_ligera(l, id)? {
        Some(m) if m.tipo.as_deref() == Some(TIPO_PENDIENTE) => Ok((id, m.trigger)),
        _ => Err(no_es_pendiente()),
    }
}

/// El id de `edit`/`done`/`cancel`, o la respuesta de error. `None` dentro: un número sin fila.
fn id_de(args: &Valor, op: &str) -> Result<Option<IdMemoria>, Respuesta> {
    match id_obligatorio(args.campo("id")) {
        IdObligatorio::Falta => Err(Respuesta::Error(format!(
            "pending {op}: `id` es obligatorio"
        ))),
        IdObligatorio::NoEsNumero => Err(Respuesta::Error(format!(
            "pending {op}: {}",
            debe_ser_numero("id")
        ))),
        IdObligatorio::SinFila => Ok(None),
        IdObligatorio::Id(id) => Ok(Some(id)),
    }
}

/// Texto opcional de `edit`: ausente no toca; cualquier otro tipo, `null` incluido, es DH-1 (Node
/// lo escribía tal cual: un número acababa como texto `7.0` y un `null` reventaba en la columna NOT
/// NULL con el error de SQLite).
fn texto_de_edicion<'a>(args: &'a Valor, campo: &str) -> Result<Option<&'a str>, Respuesta> {
    match args.campo(campo) {
        None => Ok(None),
        Some(Valor::Texto(t)) => Ok(Some(t.as_str())),
        Some(_) => Err(Respuesta::Error(format!(
            "pending edit: {}",
            debe_ser_texto(campo)
        ))),
    }
}

/// `edit`: cambia en su sitio lo que se pase; responde `{id, updated, reembedded_trigger,
/// changed_fields}`.
fn edit<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let fallo = |m: &str| Respuesta::Error(format!("pending edit: {m}"));
    let id = match id_de(args, "edit") {
        Ok(id) => id,
        Err(r) => return r,
    };
    let (trigger, lesson) = match (
        texto_de_edicion(args, "action"),
        texto_de_edicion(args, "detail"),
    ) {
        (Ok(t), Ok(l)) => (t, l),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    let cambios = CambiosPendiente {
        trigger,
        lesson,
        cue_kind: args.campo("cue_kind").map(cue_dado),
        // `null` quita el plazo; con cue `event` el almacén lo quita de todos modos.
        due_at: args
            .campo("due_at")
            .map(|v| (!v.es_nulo()).then(|| plazo(v))),
        wake_origin: args
            .campo("wake")
            .map(|v| (v == &Valor::Booleano(true)).then_some("usuario")),
    };
    let previa = match cx.base.con(|a| a.leer(|l| exigir_pendiente(l, id))) {
        Ok(p) => p,
        Err(e) => return fallo(&e.mensaje_cliente()),
    };
    let (id, trigger_actual) = previa;
    let vector = match trigger.filter(|t| *t != trigger_actual) {
        Some(t) => match cx.documentos.vector_de_documento(t) {
            Ok(v) => Some(v),
            Err(e) => return fallo(&e.to_string()),
        },
        None => None,
    };
    let hecho = cx.base.con(|a| {
        a.escribir(|t| {
            exigir_pendiente(&t.lectura(), Some(id))?;
            let r = actualizar_pendiente(t, id, &cambios, vector.as_deref())?;
            Ok((r, detalle_guardado(&t.lectura(), id)?))
        })
    });
    let (r, guardado) = match hecho {
        Ok(r) => r,
        Err(e) => return fallo(&e.mensaje_cliente()),
    };
    cx.efectos.rearmar_reloj = true;
    Respuesta::Json(objeto([
        ("id", id.a_json()),
        ("updated", Valor::Booleano(r.actualizada)),
        ("reembedded_trigger", Valor::Booleano(r.vector_cambiado)),
        (
            "changed_fields",
            Valor::Lista(
                r.campos_cambiados
                    .iter()
                    .map(|c| Valor::Texto((*c).to_string()))
                    .collect(),
            ),
        ),
        // Lo que quedó guardado (ver `add`); `null` si no hay detalle propio.
        ("detail", guardado.map_or(Valor::Nulo, Valor::Texto)),
    ]))
}

/// `done` y `cancel`: la pendiente se BORRA (muere al cumplirse o al dejar de proceder).
fn cerrar<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor, op: &str) -> Respuesta {
    let id = match id_de(args, op) {
        Ok(id) => id,
        Err(r) => return r,
    };
    let hecho = cx.base.con(|a| {
        a.escribir(|t| {
            let (id, trigger) = exigir_pendiente(&t.lectura(), id)?;
            borrar(t, id)?;
            Ok((id, trigger))
        })
    });
    let (id, trigger) = match hecho {
        Ok(r) => r,
        Err(e) => return Respuesta::Error(format!("pending {op}: {}", e.mensaje_cliente())),
    };
    cx.efectos.rearmar_reloj = true;
    Respuesta::Texto(if op == "done" {
        format!("✅ Pendiente #{id} cumplida y cerrada: {trigger}")
    } else {
        format!("🚫 Pendiente #{id} cancelada (ya no procede): {trigger}")
    })
}
