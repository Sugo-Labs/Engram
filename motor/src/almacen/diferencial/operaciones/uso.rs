//! Operaciones del arnés sobre el uso real de las memorias (`Usage` y el refresco por exposición
//! del pipeline de recall): traducen los argumentos del guion a `almacen::uso` y devuelven el JSON
//! exacto de la operación homónima de `operaciones_node.mjs`.

use super::comun::{es_verdadero, numero_o_nan};
use super::{ErrorOperacion, Registro};
use crate::almacen::uso::{marcar_util, marcar_util_lote, refrescar_por_exposicion, Marca};
use crate::almacen::{Almacen, IdMemoria};
use crate::json::Valor as Json;

/// Registra las operaciones de uso.
pub(super) fn registrar(r: Registro) -> Registro {
    r.con("marcar_util", op_marcar_util)
        .con("marcar_util_lote", op_marcar_util_lote)
        .con("refrescar_exposicion", op_refrescar_exposicion)
}

fn op_marcar_util(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let (id, valor) = (numero_o_nan(args, "id"), numero_o_nan(args, "value"));
    let r = a.escribir(|t| marcar_util(t, id, valor))?;
    Ok(r.a_json())
}

fn op_marcar_util_lote(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    // Sin lista (o con una que no lo es) se pasa vacía: el almacén responde con el error de Node
    // (`marks debe ser array no vacío`).
    let marcas: Vec<Marca> = args
        .campo("marks")
        .and_then(Json::como_lista)
        .unwrap_or_default()
        .iter()
        .map(|m| Marca {
            id: numero_o_nan(m, "id"),
            valor: numero_o_nan(m, "value"),
        })
        .collect();
    let r = a.escribir(|t| marcar_util_lote(t, &marcas))?;
    Ok(r.a_json())
}

/// `stageRefresh` no devuelve nada: el efecto se ve en el estado de la base.
fn op_refrescar_exposicion(
    a: &mut Almacen,
    args: &Json,
    reloj: i64,
) -> Result<Json, ErrorOperacion> {
    let ids: Vec<IdMemoria> = args
        .campo("ids")
        .and_then(Json::como_lista)
        .unwrap_or_default()
        .iter()
        .filter_map(|j| j.como_numero())
        .filter_map(|n| IdMemoria::desde_js(n).ok())
        .collect();
    let desacoplar = es_verdadero(args, "desacoplar");
    a.escribir(|t| refrescar_por_exposicion(t, &ids, reloj, desacoplar))?;
    Ok(Json::Nulo)
}
