//! Operaciones del arnés sobre preferencias, pendientes, despertares y handoff: traducen los
//! argumentos del guion a `almacen::pendientes` (y `pendientes::handoff`) y devuelven el JSON
//! exacto de la operación homónima de `operaciones_node.mjs`.

use super::comun::{
    entero, entero_opcional, id_memoria, id_y_creada, num, texto_o_vacio, texto_opcional,
    vector_opcional,
};
use super::{ErrorOperacion, Registro};
use crate::almacen::pendientes::handoff::{
    barrer_handoffs, guardar_handoff, leer_handoff, limpiar_handoff, listar_handoffs,
};
use crate::almacen::pendientes::{
    despertares_vencidos, fijar_limite, insertar_pendiente, limite_de_sesion, limpiar_despertar,
    listar_pendientes, pendientes_vencidas, proximo_despertar, FijarLimite, NuevaPendiente,
};
use crate::almacen::preferencias::guardar_preferencia;
use crate::almacen::{Almacen, IdMemoria};
use crate::json::{objeto, Valor as Json};

/// Registra las operaciones de pendientes, despertares, preferencias y handoff.
pub(super) fn registrar(r: Registro) -> Registro {
    r.con("preferencia", op_preferencia)
        .con("pendiente_alta", op_pendiente_alta)
        .con("pendientes", op_pendientes)
        .con("pendientes_vencidas", op_pendientes_vencidas)
        .con("proximo_despertar", op_proximo_despertar)
        .con("despertares_vencidos", op_despertares_vencidos)
        .con("limite_despertar", op_limite_despertar)
        .con("limite_despertar_fijar", op_limite_despertar_fijar)
        .con("despertar_limpiar", op_despertar_limpiar)
        .con("handoff_guardar", op_handoff_guardar)
        .con("handoff_leer", op_handoff_leer)
        .con("handoff_listar", op_handoff_listar)
        .con("handoff_limpiar", op_handoff_limpiar)
        .con("handoff_barrer", op_handoff_barrer)
}

fn op_preferencia(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let trigger = texto_o_vacio(args, "trigger")?;
    let lesson = texto_o_vacio(args, "lesson")?;
    let r = a.escribir(|t| guardar_preferencia(t, trigger, lesson))?;
    Ok(id_y_creada(r.id, r.creada))
}

fn op_pendiente_alta(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let vector = vector_opcional(args, "vector")?.unwrap_or_default();
    let nueva = NuevaPendiente {
        trigger: texto_o_vacio(args, "trigger")?,
        lesson: texto_opcional(args, "lesson")?,
        cue_kind: texto_o_vacio(args, "cueKind")?,
        due_at: entero_opcional(args, "dueAt")?,
        project_scope: texto_opcional(args, "projectScope")?,
        sector: texto_opcional(args, "sector")?,
        topic: texto_opcional(args, "topic")?,
        wake_origin: texto_opcional(args, "wakeOrigin")?,
        wake_session: texto_opcional(args, "wakeSession")?,
        generated_by_model: texto_opcional(args, "generated_by_model")?,
        generated_by_client: texto_opcional(args, "generated_by_client")?,
        generated_by_version: texto_opcional(args, "generated_by_version")?,
        generated_by_provider: texto_opcional(args, "generated_by_provider")?,
        vector: &vector,
        ..NuevaPendiente::default()
    };
    let r = a.escribir(|t| insertar_pendiente(t, &nueva))?;
    Ok(id_y_creada(r.id, r.creada))
}

/// `now` del argumento o, si falta, el reloj del paso (`now = Date.now()` de Node).
fn ahora(args: &Json, reloj: i64) -> Result<i64, ErrorOperacion> {
    Ok(entero_opcional(args, "now")?.unwrap_or(reloj))
}

fn op_pendientes(a: &mut Almacen, args: &Json, reloj: i64) -> Result<Json, ErrorOperacion> {
    let ambito = texto_opcional(args, "projectScope")?;
    let ahora = ahora(args, reloj)?;
    let filas = a.leer(|l| listar_pendientes(l, ambito, ahora))?;
    Ok(Json::Lista(
        filas.iter().map(|f| f.a_json_como_node()).collect(),
    ))
}

fn op_pendientes_vencidas(
    a: &mut Almacen,
    args: &Json,
    reloj: i64,
) -> Result<Json, ErrorOperacion> {
    let ahora = ahora(args, reloj)?;
    let filas = a.leer(|l| pendientes_vencidas(l, ahora))?;
    Ok(Json::Lista(filas.iter().map(|f| f.a_json()).collect()))
}

fn op_proximo_despertar(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let despues = entero_opcional(args, "despuesDeMs")?;
    let d = a.leer(|l| proximo_despertar(l, despues))?;
    Ok(d.map_or(Json::Nulo, |d| d.a_json()))
}

fn op_despertares_vencidos(
    a: &mut Almacen,
    args: &Json,
    reloj: i64,
) -> Result<Json, ErrorOperacion> {
    let ahora = ahora(args, reloj)?;
    let filas = a.leer(|l| despertares_vencidos(l, ahora))?;
    Ok(Json::Lista(filas.iter().map(|f| f.a_json()).collect()))
}

fn op_limite_despertar(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let sesion = texto_o_vacio(args, "sessionId")?;
    let f = a.leer(|l| limite_de_sesion(l, sesion))?;
    Ok(f.map_or(Json::Nulo, |f| f.a_json()))
}

/// Node embebe la acción cuando la fila es nueva y el guion no tiene modelo: aquí solo se
/// ejercita el camino de la fila ya viva (sin vector). Si la fila no existe, el almacén responde
/// con su error de «falta el vector», que es lo que pasaría sin modelo.
fn op_limite_despertar_fijar(
    a: &mut Almacen,
    args: &Json,
    _reloj: i64,
) -> Result<Json, ErrorOperacion> {
    let datos = FijarLimite {
        sesion: texto_o_vacio(args, "sessionId")?,
        due_at: entero(args, "dueAt")?,
        project_scope: texto_opcional(args, "projectScope")?,
        accion: texto_o_vacio(args, "action")?,
        detalle: texto_opcional(args, "detail")?,
    };
    let r = a.escribir(|t| fijar_limite(t, &datos, None))?;
    Ok(id_y_creada(r.id, r.creada))
}

fn op_despertar_limpiar(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "id")?;
    a.escribir(|t| limpiar_despertar(t, id))?;
    Ok(Json::Nulo)
}

fn op_handoff_guardar(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let resumen = texto_o_vacio(args, "resumen")?;
    let detalle = texto_opcional(args, "detalle")?;
    let ambito = texto_opcional(args, "project_scope")?;
    let r = a.escribir(|t| guardar_handoff(t, resumen, detalle, ambito))?;
    Ok(id_y_creada(r.id, r.creada))
}

fn op_handoff_leer(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let ambito = texto_opcional(args, "project_scope")?;
    let m = a.leer(|l| leer_handoff(l, ambito))?;
    Ok(m.map_or(Json::Nulo, |m| m.a_json_spark()))
}

fn op_handoff_listar(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    // `listHandoffs({activeOnly = true})`: solo `false` explícito pide todos.
    let solo_activos = args.campo("activeOnly").and_then(Json::como_booleano) != Some(false);
    let filas = a.leer(|l| listar_handoffs(l, solo_activos))?;
    Ok(Json::Lista(filas.iter().map(|m| m.a_json()).collect()))
}

fn op_handoff_limpiar(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let ambito = texto_opcional(args, "project_scope")?;
    let r = a.escribir(|t| limpiar_handoff(t, ambito))?;
    Ok(objeto([
        ("cleared", Json::Booleano(r.limpiado)),
        ("id", r.id.map_or(Json::Nulo, IdMemoria::a_json)),
    ]))
}

fn op_handoff_barrer(a: &mut Almacen, args: &Json, reloj: i64) -> Result<Json, ErrorOperacion> {
    let ttl = entero(args, "ttlMs")?;
    let ahora = ahora(args, reloj)?;
    let n = a.escribir(|t| barrer_handoffs(t, ttl, ahora))?;
    Ok(objeto([("deleted", num(n as i64))]))
}
