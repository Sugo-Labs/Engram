//! Operaciones del arnés sobre el grafo-lite (`Graph.js`): traducen los argumentos del guion a
//! `almacen::grafo` y devuelven el JSON exacto de la operación homónima de `operaciones_node.mjs`.
//!
//! Umbral de las aristas semánticas: en Node, sin `threshold` explícito, sale del backend sellado
//! en `corpus_meta` y de los anclajes del disco (`thresholdsForBackend`). Es política de dominio y
//! no del almacén, y el arnés no la reproduce: todos los guiones pasan el umbral y un guion que no
//! lo pase falla en voz alta en vez de comparar contra un valor inventado.

use super::comun::{entero_js, id_entero_js, ids_enteros, numero_opcional, opciones};
use super::{ErrorOperacion, Registro};
use crate::almacen::grafo::{
    podar_corecall, reconstruir_aristas_semanticas, refrescar_pmi, registrar_corecall,
    vecinos_del_grafo, vecinos_por_entidad, vecinos_semanticos,
};
use crate::almacen::Almacen;
use crate::json::{objeto, Valor as Json};

/// Vecinos por defecto por nodo de las aristas semánticas (`Graph.js:368`).
const MAX_POR_NODO_POR_DEFECTO: usize = 10;

/// `Number.isInteger(max_per_node) && max_per_node > 0 ? max_per_node : 10`. Pública para el
/// arnés: la comprobación de DA-1 debe usar el MISMO `k` que la operación, no una copia.
pub(in crate::almacen::diferencial) fn max_por_nodo(opciones: &Json) -> usize {
    entero_js(opciones, "max_per_node")
        .filter(|n| *n > 0)
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(MAX_POR_NODO_POR_DEFECTO)
}

/// Registra las operaciones del grafo.
pub(super) fn registrar(r: Registro) -> Registro {
    r.con("co_recall", op_co_recall)
        .con("co_recall_podar", op_co_recall_podar)
        .con("vecinos_entidad", op_vecinos_entidad)
        .con("aristas_semanticas", op_aristas_semanticas)
        .con("vecinos_semanticos", op_vecinos_semanticos)
        .con("refrescar_pmi", op_refrescar_pmi)
        .con("vecinos_grafo", op_vecinos_grafo)
}

/// `recordCoRecall(ids, ts = Date.now())`.
fn op_co_recall(a: &mut Almacen, args: &Json, reloj: i64) -> Result<Json, ErrorOperacion> {
    let ids = ids_enteros(args, "ids");
    let ts = entero_js(args, "ts").unwrap_or(reloj);
    let pares = a.escribir(|t| registrar_corecall(t, &ids, ts))?;
    Ok(objeto([("pairs", Json::Numero(pares as f64))]))
}

/// `pruneCoRecall({ graceDays = 30, now = Date.now() })`.
fn op_co_recall_podar(a: &mut Almacen, args: &Json, reloj: i64) -> Result<Json, ErrorOperacion> {
    let dias = numero_opcional(args, "graceDays")?.unwrap_or(30.0);
    let ahora = entero_js(args, "now").unwrap_or(reloj);
    let borradas = a.escribir(|t| podar_corecall(t, dias, ahora))?;
    Ok(objeto([("deleted", Json::Numero(borradas as f64))]))
}

/// `getEntityNeighbors(semillas, opciones)`.
fn op_vecinos_entidad(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let semillas = ids_enteros(args, "semillas");
    let o = opciones(args);
    let excluir = ids_enteros(o, "excludeIds");
    let limite = entero_js(o, "limit");
    let vecinos = a.leer(|l| vecinos_por_entidad(l, &semillas, limite, &excluir))?;
    Ok(Json::Lista(vecinos.iter().map(|v| v.a_json()).collect()))
}

/// `buildSemanticEdges(opciones)`.
fn op_aristas_semanticas(a: &mut Almacen, args: &Json, reloj: i64) -> Result<Json, ErrorOperacion> {
    let o = opciones(args);
    let Some(umbral) = numero_opcional(o, "threshold")? else {
        return Err(ErrorOperacion::con_mensaje(
            "el arnés exige `threshold` explícito en aristas_semanticas",
        ));
    };
    let max = max_por_nodo(o);
    let r = a.escribir(|t| reconstruir_aristas_semanticas(t, umbral, max, reloj))?;
    Ok(r.a_json())
}

/// `getSemanticNeighbors(semillas, opciones)`.
fn op_vecinos_semanticos(
    a: &mut Almacen,
    args: &Json,
    _reloj: i64,
) -> Result<Json, ErrorOperacion> {
    let semillas = ids_enteros(args, "semillas");
    let o = opciones(args);
    let excluir = ids_enteros(o, "excludeIds");
    let limite = entero_js(o, "limit");
    let vecinos = a.leer(|l| vecinos_semanticos(l, &semillas, limite, &excluir))?;
    Ok(Json::Lista(vecinos.iter().map(|v| v.a_json()).collect()))
}

/// `refreshPMIGraph()`.
fn op_refrescar_pmi(a: &mut Almacen, _args: &Json, reloj: i64) -> Result<Json, ErrorOperacion> {
    let r = a.escribir(|t| refrescar_pmi(t, reloj))?;
    Ok(r.a_json())
}

/// `getGraphNeighbors(id, topN, minPMI)`.
fn op_vecinos_grafo(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let Some(id) = id_entero_js(args, "id") else {
        return Err(ErrorOperacion::con_mensaje("falta el argumento «id»"));
    };
    let tope = numero_opcional(args, "topN")?;
    let minimo = numero_opcional(args, "minPMI")?;
    let vecinos = a.leer(|l| vecinos_del_grafo(l, id, tope, minimo))?;
    Ok(Json::Lista(vecinos.iter().map(|v| v.a_json()).collect()))
}
