//! Operaciones del arnés sobre memorias (`SparkStore` de Node): cada una traduce los argumentos
//! del guion a la función tipada de `almacen::memorias` y el resultado, a la forma JSON exacta
//! de la operación del mismo nombre en `operaciones_node.mjs`.

use super::comun::{id_memoria, numero_opcional, texto_o_vacio, texto_opcional, vector_opcional};
use super::{ErrorOperacion, Registro};
use crate::almacen::grafo::poner_entidades;
use crate::almacen::memorias::{
    alta, borrar, cambiar, cobertura_leccion, listar_por_tipo, poner_vector_faltante,
    poner_vector_leccion, por_hash, por_id, por_id_ligera, CamposEditables, NuevaMemoria,
};
use crate::almacen::{Almacen, Espacio};
use crate::json::{objeto, Valor as Json};

/// Registra las operaciones de memorias.
pub(super) fn registrar(r: Registro) -> Registro {
    r.con("alta", op_alta)
        .con("cambio", op_cambio)
        .con("baja", op_baja)
        .con("vector_leccion", op_vector_leccion)
        .con("vector_faltante", op_vector_faltante)
        .con("por_id", op_por_id)
        .con("por_id_ligera", op_por_id_ligera)
        .con("por_hash", op_por_hash)
        .con("listar_tipo", op_listar_tipo)
        .con("cobertura_leccion", op_cobertura_leccion)
        .con("entidades", op_entidades)
        .con("vector_quitar", op_vector_quitar)
}

fn propio(args: &Json, campo: &str) -> Result<Option<String>, ErrorOperacion> {
    Ok(texto_opcional(args, campo)?.map(str::to_owned))
}

/// Lista de textos de un argumento: `null` y los que no son texto se ignoran (como
/// `if (raw == null) continue` de `setMemoryEntities`).
fn textos(args: &Json, campo: &str) -> Vec<String> {
    args.campo(campo)
        .and_then(Json::como_lista)
        .map(|l| {
            l.iter()
                .filter_map(|e| e.como_texto().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn op_alta(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let nueva = NuevaMemoria {
        trigger: texto_o_vacio(args, "trigger")?.to_owned(),
        lesson: texto_o_vacio(args, "lesson")?.to_owned(),
        evidence: propio(args, "evidence")?,
        sector: propio(args, "sector")?,
        topic: propio(args, "topic")?,
        project_scope: propio(args, "project_scope")?,
        source_path: propio(args, "source_path")?,
        origin: propio(args, "origin")?,
        anchor: propio(args, "anchor")?,
        generated_by_model: propio(args, "generated_by_model")?,
        generated_by_client: propio(args, "generated_by_client")?,
        generated_by_version: propio(args, "generated_by_version")?,
        generated_by_provider: propio(args, "generated_by_provider")?,
        importance: numero_opcional(args, "importance")?,
        volatility: numero_opcional(args, "volatility")?,
        visibility: propio(args, "visibility")?,
        entidades: textos(args, "entities"),
        // Sin vector, el vector vacío: el almacén lo rechaza con su error tipado (DA-5).
        vector: vector_opcional(args, "vector")?.unwrap_or_default(),
        vector_leccion: vector_opcional(args, "vector_leccion")?,
    };
    let r = a.escribir(|t| alta(t, &nueva))?;
    Ok(objeto([
        ("id", Json::Numero(r.id.valor() as f64)),
        ("duplicate", Json::Booleano(r.duplicada)),
    ]))
}

/// Campo editable: ausente = no tocar; `null` = poner NULL; texto = ese texto.
fn editable(campos: Option<&Json>, nombre: &str) -> Result<Option<Option<String>>, ErrorOperacion> {
    match campos.and_then(|c| c.campo(nombre)) {
        None => Ok(None),
        Some(Json::Nulo) => Ok(Some(None)),
        Some(v) => v
            .como_texto()
            .map(|t| Some(Some(t.to_owned())))
            .ok_or_else(|| ErrorOperacion::con_mensaje(format!("«{nombre}» no es un texto"))),
    }
}

fn op_cambio(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "id")?;
    let c = args.campo("campos");
    let campos = CamposEditables {
        project_scope: editable(c, "project_scope")?,
        sector: editable(c, "sector")?,
        topic: editable(c, "topic")?,
        trigger: editable(c, "trigger")?,
        lesson: editable(c, "lesson")?,
        evidence: editable(c, "evidence")?,
        source_path: editable(c, "source_path")?,
    };
    let v = vector_opcional(args, "vector")?;
    let vl = vector_opcional(args, "vector_leccion")?;
    let hecho = a.escribir(|t| cambiar(t, id, &campos, v.as_deref(), vl.as_deref()))?;
    Ok(objeto([("updated", Json::Booleano(hecho))]))
}

fn op_baja(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "id")?;
    let borrada = a.escribir(|t| borrar(t, id))?;
    Ok(objeto([("deleted", Json::Booleano(borrada))]))
}

fn op_vector_leccion(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "id")?;
    let v = vector_opcional(args, "vector")?.unwrap_or_default();
    a.escribir(|t| poner_vector_leccion(t, id, &v))?;
    Ok(Json::Nulo)
}

fn op_vector_faltante(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "id")?;
    let v = vector_opcional(args, "vector")?.unwrap_or_default();
    let puesto = a.escribir(|t| poner_vector_faltante(t, id, &v))?;
    Ok(Json::Booleano(puesto))
}

fn op_por_id(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "id")?;
    let m = a.leer(|l| por_id(l, id))?;
    Ok(m.map_or(Json::Nulo, |m| m.a_json_spark()))
}

fn op_por_id_ligera(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "id")?;
    let m = a.leer(|l| por_id_ligera(l, id))?;
    Ok(m.map_or(Json::Nulo, |m| m.a_json()))
}

fn op_por_hash(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let hash = texto_o_vacio(args, "hash")?;
    let m = a.leer(|l| por_hash(l, hash))?;
    Ok(m.map_or(Json::Nulo, |m| m.a_json_spark()))
}

fn op_listar_tipo(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let tipo = texto_o_vacio(args, "tipo")?;
    let filas = a.leer(|l| listar_por_tipo(l, tipo))?;
    Ok(Json::Lista(
        filas.iter().map(|m| m.a_json_spark()).collect(),
    ))
}

fn op_cobertura_leccion(
    a: &mut Almacen,
    _args: &Json,
    _reloj: i64,
) -> Result<Json, ErrorOperacion> {
    let c = a.leer(cobertura_leccion)?;
    Ok(objeto([
        ("total_memories", Json::Numero(c.total_memorias as f64)),
        ("has_lesson_vectors", Json::Numero(c.vectores_lesson as f64)),
        ("coverage_percent", Json::Numero(c.porcentaje)),
    ]))
}

/// `Graph.setMemoryEntities` (el resto del grafo es del paso 8; esta pieza la necesita el alta).
fn op_entidades(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "id")?;
    let lista = textos(args, "entidades");
    let reemplazar = args.campo("reemplazar").and_then(Json::como_booleano) == Some(true);
    let r = a.escribir(|t| poner_entidades(t, id, &lista, reemplazar))?;
    Ok(objeto([
        ("added", Json::Numero(r.anadidas as f64)),
        ("distinct", Json::Numero(r.distintas as f64)),
    ]))
}

/// Preparación del arnés (no es del almacén): quita el vector de trigger de una memoria para
/// dejarla embebible y sin vector, el punto de partida de DA-6.
fn op_vector_quitar(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "id")?;
    let quitado = a.escribir(|t| t.quitar_vector(Espacio::Trigger, id))?;
    Ok(Json::Booleano(quitado))
}
