//! Operaciones del arnés sobre el juez continuo: traducen los argumentos del guion a
//! `almacen::experimentos` y devuelven el JSON exacto de la operación homónima de
//! `operaciones_node.mjs`.

use super::comun::{entero, numero_opcional, texto_opcional};
use super::{ErrorOperacion, Registro};
use crate::almacen::experimentos::{activo, crear, sellar_resultado, NuevoExperimento, Resultado};
use crate::almacen::Almacen;
use crate::json::Valor as Json;

/// Registra las operaciones de experimentos.
pub(super) fn registrar(r: Registro) -> Registro {
    r.con("experimento_crear", op_crear)
        .con("experimento_activo", op_activo)
        .con("experimento_resultado", op_resultado)
}

fn op_crear(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    // Un nombre que no es texto es «sin nombre» para Node (`typeof name !== 'string'`).
    let nuevo = NuevoExperimento {
        name: texto_opcional(args, "name").ok().flatten().unwrap_or(""),
        arm_a: args.campo("armA"),
        arm_b: args.campo("armB"),
        kind: texto_opcional(args, "kind")?,
        p_min: numero_opcional(args, "pMin")?,
        n_min: numero_opcional(args, "nMin")?,
        n_max: numero_opcional(args, "nMax")?,
    };
    let r = a.escribir(|t| crear(t, &nuevo))?;
    Ok(r.a_json())
}

fn op_activo(a: &mut Almacen, _args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    Ok(a.leer(activo)?.unwrap_or(Json::Nulo))
}

fn op_resultado(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = entero(args, "id")?;
    let r = Resultado {
        wins_a: numero_opcional(args, "winsA")?.unwrap_or(0.0),
        wins_b: numero_opcional(args, "winsB")?.unwrap_or(0.0),
        p_b: numero_opcional(args, "pB")?.unwrap_or(0.0),
        veredicto: texto_opcional(args, "verdict")?.unwrap_or(""),
    };
    let s = a.escribir(|t| sellar_resultado(t, id, &r))?;
    Ok(s.a_json())
}
