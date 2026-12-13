//! `stats` (`handleStats` de `engram-app.js`): `stats.getStats({verbose: args?.verbose === true})`.
//!
//! Los agregados y su forma JSON son de [`crate::almacen::estadisticas`]; aquí solo se lee el
//! único argumento con la regla de Node (`=== true`: un `"true"` o un `1` no cuentan).

use super::super::{Base, Contexto, Respuesta};
use crate::almacen::estadisticas::estadisticas;
use crate::error::ErrorAlmacen;
use crate::json::Valor;

/// `stats`: estadísticas globales del corpus en JSON (`Error en tool stats: …` si la consulta
/// falla).
pub fn stats<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let verbose = args.campo("verbose") == Some(&Valor::Booleano(true));
    match estadisticas_json(cx.base, verbose) {
        Ok(v) => Respuesta::Json(v),
        Err(e) => Respuesta::Error(format!("Error en tool stats: {}", e.mensaje_cliente())),
    }
}

/// Las estadísticas del corpus ya en JSON: UN dueño para la herramienta `stats` y para
/// `GET /mcp/stats` del REST local (que las envuelve en `{stats}`), de modo que las dos superficies
/// cuenten lo mismo.
///
/// # Errors
/// El de la lectura del almacén.
pub fn estadisticas_json<B: Base>(base: &B, verbose: bool) -> Result<Valor, ErrorAlmacen> {
    base.con(|a| a.leer(|l| estadisticas(l, verbose)))
        .map(|e| e.a_json())
}
