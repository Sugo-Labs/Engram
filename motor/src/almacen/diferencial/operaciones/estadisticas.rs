//! Operaciones del arnés sobre listados y estadísticas del corpus: traducen los argumentos del
//! guion a `almacen::estadisticas` y devuelven el JSON exacto de la operación homónima de
//! `operaciones_node.mjs`.

use super::comun::es_verdadero;
use super::{ErrorOperacion, Registro};
use crate::almacen::estadisticas::{
    contar_topics, conteo_de_compartidas, estadisticas, listar_memorias, utilidad_por_origen,
    FiltrosListado, Reparto,
};
use crate::almacen::Almacen;
use crate::json::{objeto, Objeto, Valor as Json};

/// Registra las operaciones de listados y estadísticas.
pub(super) fn registrar(r: Registro) -> Registro {
    r.con("listar_memorias", op_listar_memorias)
        .con("estadisticas", op_estadisticas)
        .con("utilidad_por_origen", op_utilidad_por_origen)
        .con("topics_contar", op_topics_contar)
        .con("compartidas", op_compartidas)
}

fn op_listar_memorias(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    // La traducción es la del dueño (la misma que usa la herramienta `list_memories`).
    let vacio = Objeto::new();
    let f = args
        .campo("filtros")
        .and_then(Json::como_objeto)
        .unwrap_or(&vacio);
    let filtros =
        FiltrosListado::desde_js(f).map_err(|e| ErrorOperacion::con_mensaje(e.to_string()))?;
    let filas = a.leer(|l| listar_memorias(l, &filtros))?;
    Ok(Json::Lista(filas.iter().map(|f| f.a_json()).collect()))
}

fn op_estadisticas(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let verbose = args
        .campo("opciones")
        .is_some_and(|o| es_verdadero(o, "verbose"));
    let e = a.leer(|l| estadisticas(l, verbose))?;
    Ok(e.a_json())
}

fn op_utilidad_por_origen(
    a: &mut Almacen,
    _args: &Json,
    _reloj: i64,
) -> Result<Json, ErrorOperacion> {
    let filas = a.leer(utilidad_por_origen)?;
    Ok(Json::Lista(filas.iter().map(|f| f.a_json()).collect()))
}

fn op_topics_contar(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let todas = es_verdadero(args, "include_superseded");
    let filas = a.leer(|l| contar_topics(l, todas))?;
    Ok(Json::Lista(filas.iter().map(reparto_a_json).collect()))
}

/// `{topic, n}`: la forma de `topicCounts`.
fn reparto_a_json(r: &Reparto) -> Json {
    objeto([
        ("topic", Json::Texto(r.clave.clone())),
        ("n", Json::Numero(r.n as f64)),
    ])
}

fn op_compartidas(a: &mut Almacen, _args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let c = a.leer(conteo_de_compartidas)?;
    Ok(objeto([
        ("total", Json::Numero(c.total as f64)),
        ("team", Json::Numero(c.team as f64)),
        ("private", Json::Numero(c.private as f64)),
    ]))
}
