//! Las rutas del REST: ruta y método exactos hacia su función. Cada familia vive en su módulo y
//! solo TRADUCE (cuerpo JSON ⇄ llamada al dueño ⇄ código HTTP); la lógica de datos es del dueño
//! al que llama, el mismo que usa el método de la tubería equivalente.
//!
//! - [`colmena`]: `POST /mcp/share`, `/mcp/unshare`, `GET /api/hive/status` y
//!   `GET /api/hive/trafico`.
//! - [`memoria`]: `GET /mcp/stats` y `/mcp/list_memories`.
//! - [`preferencias`]: `GET /mcp/get_preferences` y los `POST` de preferencias (adaptadores de la
//!   puerta humana, origen `panel`).
//! - [`pendientes`]: `GET`/`POST /api/pendientes`.
//! - [`entorno`]: `GET`/`PUT /api/env`.
//! - [`demonio`]: `GET /api/daemon/status`.
//! - [`mapa`]: `POST /api/mapa` y `/api/mapa/entidad`, el mapa del corpus.
//! - [`salud`]: `GET /mcp/health` y `GET /api/doctor`.
//! - [`sesion`]: `POST /api/sesion` (el canje del vale, que el enrutador atiende sin sesión),
//!   `/api/sesion/latido` y `/api/sesion/cerrar`.

mod colmena;
mod demonio;
mod entorno;
mod mapa;
mod memoria;
mod pendientes;
mod preferencias;
mod salud;
pub(super) mod sesion;

use super::doctor::ServicioDoctor;
use super::respuesta::error_json;
use crate::compat_js::{es_entero_js, es_verdadero_js};
use crate::demonio::estado::Estado;
use crate::json::{leer, objeto, Valor};
use crate::red::http::servidor::{MetodoHttp, PeticionHttp, RespuestaHttp};

/// La respuesta de la ruta, o `None` si ninguna casa (el enrutador sigue con el estático y el 404).
pub(super) fn despachar(
    estado: &Estado,
    doctor: &ServicioDoctor,
    p: &PeticionHttp,
) -> Option<RespuestaHttp> {
    // Cadenas de ruta: no hay un enum que enumerar, así que el comodín es inevitable y solo
    // significa «no es una ruta de la API».
    match (&p.metodo, p.ruta.as_str()) {
        (MetodoHttp::Get, "/mcp/health") => Some(salud::salud(estado, p)),
        (MetodoHttp::Post, "/mcp/share") => Some(colmena::cambiar(estado, p, "team")),
        (MetodoHttp::Post, "/mcp/unshare") => Some(colmena::cambiar(estado, p, "private")),
        (MetodoHttp::Get, "/api/hive/status") => Some(colmena::estado_de_la_colmena(estado)),
        (MetodoHttp::Get, "/api/hive/trafico") => Some(colmena::trafico(estado, p)),
        (MetodoHttp::Get, "/mcp/stats") => Some(memoria::estadisticas(estado, p)),
        (MetodoHttp::Get, "/mcp/list_memories") => Some(memoria::memorias(estado, p)),
        (MetodoHttp::Get, "/mcp/get_preferences") => Some(preferencias::preferencias(estado)),
        (MetodoHttp::Post, "/mcp/set_preference") => {
            Some(preferencias::guardar_preferencia(estado, p))
        }
        (MetodoHttp::Post, "/mcp/edit_preference") => {
            Some(preferencias::editar_preferencia(estado, p))
        }
        (MetodoHttp::Post, "/mcp/delete_preference") => {
            Some(preferencias::eliminar_preferencia(estado, p))
        }
        (MetodoHttp::Get, "/api/pendientes") => Some(pendientes::listar(estado)),
        (MetodoHttp::Post, "/api/pendientes") => Some(pendientes::actuar(estado, p)),
        (MetodoHttp::Get, "/api/daemon/status") => Some(demonio::estado_del_demonio(estado)),
        (MetodoHttp::Get, "/api/doctor") => Some(salud::doctor(doctor)),
        (MetodoHttp::Get, "/api/env") => Some(entorno::leer(estado)),
        (MetodoHttp::Put, "/api/env") => Some(entorno::escribir(estado, p)),
        (MetodoHttp::Post, "/api/sesion/latido") => Some(sesion::latido()),
        (MetodoHttp::Post, "/api/sesion/cerrar") => Some(sesion::cerrar(estado, p)),
        (MetodoHttp::Post, "/api/mapa") => Some(mapa::mapa(estado, p)),
        (MetodoHttp::Post, "/api/mapa/entidad") => Some(mapa::entidad(estado, p)),
        _ => None,
    }
}

/// El cuerpo de un `POST`/`PUT` como lo lee el REST de Node: `JSON.parse` y, si falla o el valor es
/// falso (`null`, `0`, `false`, `""`), `{}` (`payload || {}`). Un cuerpo vacío o inválido NO es un
/// 400 por sí mismo: cada ruta valida lo que necesita y se queja con su mensaje.
pub(super) fn cuerpo_o_vacio(p: &PeticionHttp) -> Valor {
    // `body += chunk.toString()`: UTF-8 con sustitución de lo inválido.
    let texto = String::from_utf8_lossy(&p.cuerpo);
    match leer(&texto) {
        Ok(v) if es_verdadero_js(&v) => v,
        _ => objeto([]),
    }
}

/// `assertPositiveInt`: entero de JSON mayor o igual que 1, o el mensaje de Node.
pub(super) fn id_positivo(v: Option<&Valor>) -> Result<f64, String> {
    match v {
        Some(Valor::Numero(n)) if es_entero_js(*n) && *n >= 1.0 => Ok(*n),
        _ => Err("id debe ser un entero positivo".to_string()),
    }
}

/// Un rechazo `{error, isError}` con el estado dado, para que las rutas no repitan el nombre.
pub(super) fn rechazo(estado: u16, mensaje: &str) -> RespuestaHttp {
    error_json(estado, mensaje)
}
