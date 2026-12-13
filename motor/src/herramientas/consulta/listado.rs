//! `list_memories` (`handleListMemories` de `engram-app.js`): `buildListResponse(args, stats)`.
//!
//! La herramienta solo compone: la respuesta canónica (desenvolver `options`, límite por defecto,
//! proyección compacta o detallada) es de [`construir_respuesta_de_listado`], la traducción de los
//! filtros es de [`FiltrosListado::desde_js`] y la consulta, de [`listar_memorias`].

use super::super::{Base, Contexto, Respuesta};
use crate::almacen::estadisticas::{listar_memorias, FiltrosListado};
use crate::error::{ErrorAlmacen, ErrorListado};
use crate::json::Valor;
use crate::listado::construir_respuesta_de_listado;

/// Lo que puede fallar al listar: los filtros o la proyección (del listado) y la consulta (del
/// almacén). Cada uno conserva el texto que el cliente vería en Node.
enum Fallo {
    Listado(ErrorListado),
    Almacen(ErrorAlmacen),
}

impl From<ErrorListado> for Fallo {
    fn from(e: ErrorListado) -> Self {
        Fallo::Listado(e)
    }
}

impl From<ErrorAlmacen> for Fallo {
    fn from(e: ErrorAlmacen) -> Self {
        Fallo::Almacen(e)
    }
}

impl Fallo {
    fn mensaje(&self) -> String {
        match self {
            Fallo::Listado(e) => e.to_string(),
            Fallo::Almacen(e) => e.mensaje_cliente(),
        }
    }
}

/// `list_memories`: listado de inspección del corpus en JSON.
///
/// Errores (`Error en tool list_memories: …`): los de SQLite tal cual (un `limit` fraccionario,
/// `null` o enorme da `datatype mismatch`, como en Node) y los de DH-1 para filtros con tipos
/// ajenos al esquema.
pub fn list_memories<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    match listado(cx.base, args) {
        Ok(v) => Respuesta::Json(v),
        Err(mensaje) => Respuesta::Error(format!("Error en tool list_memories: {mensaje}")),
    }
}

/// El listado de inspección ya en JSON, con el texto del error si falla: UN dueño para la
/// herramienta y para `GET /mcp/list_memories` del REST local (que añade `total`).
///
/// # Errors
/// El texto que vería el cliente: el de SQLite o el de los filtros mal tipados.
pub fn listado<B: Base>(base: &B, args: &Valor) -> Result<Valor, String> {
    construir_respuesta_de_listado(args, |f| {
        let filtros = FiltrosListado::desde_js(f)?;
        let filas = base.con(|a| a.leer(|l| listar_memorias(l, &filtros)))?;
        Ok::<_, Fallo>(filas.iter().map(|m| m.a_json()).collect())
    })
    .map_err(|e| e.mensaje())
}
