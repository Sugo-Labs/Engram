//! Operaciones del arnés sobre la colmena: traducen los argumentos del guion a
//! `almacen::colmena` y devuelven el JSON exacto de la operación homónima de
//! `operaciones_node.mjs`.

use super::comun::{entero_opcional, id_memoria, texto_opcional};
use super::{ErrorOperacion, Registro};
use crate::almacen::colmena::{
    actividad, contar_entregas, contar_entregas_de, fijar_visibilidad, listar_entregas,
    registrar_entregas,
};
use crate::almacen::{Almacen, IdMemoria};
use crate::json::{objeto, Objeto, Valor as Json};

/// Registra las operaciones de la colmena.
pub(super) fn registrar(r: Registro) -> Registro {
    r.con("colmena_registrar", op_registrar)
        .con("colmena_contar", op_contar)
        .con("colmena_contar_lote", op_contar_lote)
        .con("colmena_listar", op_listar)
        .con("colmena_actividad", op_actividad)
        .con("visibilidad", op_visibilidad)
}

/// Lista de ids de Spark de un argumento; lo que no es un número, o no es un id de memoria
/// (entero ≥ 1), se descarta: es lo que `registrarEntregas` hace con `Number.isInteger(id) && id > 0`
/// y, en las consultas, un id < 1 no casa con ninguna fila.
fn ids(args: &Json, campo: &str) -> Vec<IdMemoria> {
    args.campo(campo)
        .and_then(Json::como_lista)
        .unwrap_or_default()
        .iter()
        .filter_map(|j| j.como_numero())
        .filter_map(|n| IdMemoria::desde_js(n).ok())
        .collect()
}

fn op_registrar(a: &mut Almacen, args: &Json, reloj: i64) -> Result<Json, ErrorOperacion> {
    let ids = ids(args, "sparkIds");
    let ask = texto_opcional(args, "askId")?;
    let dueno = texto_opcional(args, "toOwner")?;
    let peer = texto_opcional(args, "toPeer")?;
    let servido = entero_opcional(args, "servedAt")?.unwrap_or(reloj);
    let n = a.escribir(|t| registrar_entregas(t, &ids, ask, dueno, peer, servido))?;
    Ok(objeto([("inserted", Json::Numero(n as f64))]))
}

fn op_contar(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "sparkId")?;
    let n = a.leer(|l| contar_entregas(l, id))?;
    Ok(Json::Numero(n as f64))
}

fn op_contar_lote(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let ids = ids(args, "sparkIds");
    let mapa = a.leer(|l| contar_entregas_de(l, &ids))?;
    let mut o = Objeto::new();
    for (id, n) in mapa {
        o.insertar(id.to_string(), Json::Numero(n as f64));
    }
    Ok(Json::Objeto(o))
}

fn op_listar(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "sparkId")?;
    let filas = a.leer(|l| listar_entregas(l, id))?;
    Ok(Json::Lista(filas.iter().map(|e| e.a_json()).collect()))
}

fn op_actividad(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let limite = entero_opcional(args, "limit")?;
    let r = a.leer(|l| actividad(l, limite))?;
    Ok(r.a_json())
}

fn op_visibilidad(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let ids: Vec<f64> = args
        .campo("ids")
        .and_then(Json::como_lista)
        .unwrap_or_default()
        .iter()
        .map(|j| j.como_numero().unwrap_or(f64::NAN))
        .collect();
    let visibilidad = texto_opcional(args, "visibility")?.unwrap_or("");
    let r = a.escribir(|t| fijar_visibilidad(t, &ids, visibilidad))?;
    Ok(r.a_json())
}
