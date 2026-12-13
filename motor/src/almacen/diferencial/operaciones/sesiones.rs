//! Operaciones del arnés sobre las sesiones: traducen los argumentos del guion a
//! `almacen::sesiones` y devuelven el JSON exacto de la operación homónima de
//! `operaciones_node.mjs`.

use super::comun::{entero_opcional, es_verdadero, numero_opcional, texto_opcional};
use super::{ErrorOperacion, Registro};
use crate::almacen::sesiones::{
    buscar, desglose_por_cliente, fijar_modelo, podar, reparar_clientes_mal_etiquetados, tocar,
    turnos_de, Toque,
};
use crate::almacen::Almacen;
use crate::json::{objeto, Valor as Json};

/// Registra las operaciones de sesiones.
pub(super) fn registrar(r: Registro) -> Registro {
    r.con("sesion_tocar", op_tocar)
        .con("sesion_modelo", op_modelo)
        .con("sesion_podar", op_podar)
        .con("sesion_desglose", op_desglose)
        .con("sesion_turnos", op_turnos)
        .con("sesion_buscar", op_buscar)
        .con("sesion_reparar", op_reparar)
}

/// `now` del argumento o, si falta, el reloj del paso (`now = Date.now()` de Node).
fn ahora(args: &Json, reloj: i64) -> Result<i64, ErrorOperacion> {
    Ok(entero_opcional(args, "now")?.unwrap_or(reloj))
}

fn op_tocar(a: &mut Almacen, args: &Json, reloj: i64) -> Result<Json, ErrorOperacion> {
    let toque = Toque {
        client_id: texto_opcional(args, "client_id")?,
        ide_session_id: texto_opcional(args, "ide_session_id")?,
        kind: texto_opcional(args, "kind")?,
        model: texto_opcional(args, "model")?,
        provider: texto_opcional(args, "provider")?,
        boot_source: texto_opcional(args, "boot_source")?,
        client_surface: texto_opcional(args, "client_surface")?,
    };
    let ahora = ahora(args, reloj)?;
    let r = a.escribir(|t| tocar(t, &toque, ahora))?;
    Ok(r.a_json())
}

fn op_modelo(a: &mut Almacen, args: &Json, reloj: i64) -> Result<Json, ErrorOperacion> {
    let cliente = texto_opcional(args, "client_id")?;
    let sesion = texto_opcional(args, "ide_session_id")?;
    let modelo = texto_opcional(args, "model")?;
    let proveedor = texto_opcional(args, "provider")?;
    let ahora = ahora(args, reloj)?;
    let r = a.escribir(|t| fijar_modelo(t, cliente, sesion, modelo, proveedor, ahora))?;
    Ok(r.a_json())
}

fn op_podar(a: &mut Almacen, args: &Json, reloj: i64) -> Result<Json, ErrorOperacion> {
    let edad = numero_opcional(args, "maxAgeDays")?;
    let ahora = ahora(args, reloj)?;
    let n = a.escribir(|t| podar(t, edad, ahora))?;
    Ok(objeto([("deleted", Json::Numero(n as f64))]))
}

fn op_desglose(a: &mut Almacen, _args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let c = a.leer(desglose_por_cliente)?;
    Ok(Json::Lista(c.iter().map(|c| c.a_json()).collect()))
}

fn op_turnos(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let cliente = texto_opcional(args, "client_id")?;
    let sesion = texto_opcional(args, "ide_session_id")?;
    let n = a.leer(|l| turnos_de(l, cliente, sesion))?;
    Ok(n.map_or(Json::Nulo, |n| Json::Numero(n as f64)))
}

fn op_buscar(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let cliente = texto_opcional(args, "client_id")?;
    let sesion = texto_opcional(args, "ide_session_id")?;
    let s = a.leer(|l| buscar(l, cliente, sesion))?;
    Ok(s.map_or(Json::Nulo, |s| s.a_json()))
}

fn op_reparar(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let simulacro = es_verdadero(args, "dryRun");
    let r = a.escribir(|t| reparar_clientes_mal_etiquetados(t, simulacro))?;
    Ok(r.a_json())
}
