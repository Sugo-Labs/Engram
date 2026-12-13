//! El ALTA del nodo en la Colmena (porte de `join` de `src/hive-identity.js`): canjea una clave de
//! alta contra el panel y guarda la identidad.
//!
//! Es el único sitio que crea una identidad nueva; el fichero y su escritura atómica y privada son
//! de [`Identidad`], y las peticiones al panel comparten con la renovación sus plazos, su regla de
//! transporte y su lectura de la respuesta (`colmena::panel`). Esta función corre en el proceso de
//! CONSOLA, no en el demonio: así el alta funciona con el demonio parado (como en Node) y ni la
//! clave de canje ni la clave privada cruzan la tubería del demonio.
//!
//! Garantías, en este orden:
//!
//! - El par Ed25519 se genera ANTES de la red y solo sube la clave PÚBLICA; si el panel rechaza el
//!   canje o contesta algo inservible no se escribe NADA (ni siquiera un fichero a medias: la
//!   escritura es temporal más renombrado).
//! - La clave de canje es un secreto de un solo uso: nunca aparece en un mensaje de error ni en un
//!   registro.
//! - Una identidad nueva sobre otra existente la sustituye entera (el canje da otro nodo); la
//!   anterior queda revocable en el panel por quien administra.
//!
//! Puerta pública: [`SolicitudDeAlta`], [`ErrorDeAlta`] y [`dar_de_alta`].

use std::fmt;
use std::path::Path;

use super::identidad::{ErrorIdentidad, Identidad};
use super::panel::{motivo_del_panel, opciones_con_secreto, pedir_json, url_del_panel};
use crate::cifra::ClavePrivadaEd25519;
use crate::json::{escribir, objeto, Valor};
use crate::red::http::Peticion;

/// Ruta del canje en el panel.
const RUTA_DEL_CANJE: &str = "/api/v1/nodes/redeem";

/// Lo que hace falta para dar de alta un nodo.
#[derive(Debug, Clone, Copy)]
pub struct SolicitudDeAlta<'a> {
    /// Clave de alta emitida por el panel. Secreto de un solo uso.
    pub clave: &'a str,
    /// URL base del panel.
    pub panel_url: &'a str,
    /// Nombre legible del equipo, que ayuda al panel a identificar el nodo.
    pub nombre_dispositivo: Option<&'a str>,
}

/// Por qué no se pudo dar de alta el nodo. Ningún texto lleva la clave de canje ni la clave
/// privada; los mensajes son los de Node salvo el nombre de la orden que citan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorDeAlta {
    /// No se dio clave de alta.
    FaltaLaClave,
    /// No se dio URL del panel.
    FaltaElPanel,
    /// URL del panel ilegible o transporte inseguro (el texto lo dice).
    Panel(String),
    /// El sistema no pudo dar bytes aleatorios para la clave del nodo.
    SinAleatorio,
    /// No se pudo hablar con el panel (red, plazo, TLS).
    SinRed(String),
    /// El panel rechazó la clave (4xx): lo que dijo en `error`, o el estado.
    ClaveRechazada(String),
    /// El panel no está en condiciones (5xx u otro estado no exitoso).
    PanelCaido(u16),
    /// El panel contestó sin `node_id` o sin `carnet`.
    RespuestaIncompleta,
    /// La identidad resultante no es válida (carnet ilegible…) o no se pudo guardar.
    Identidad(ErrorIdentidad),
}

impl fmt::Display for ErrorDeAlta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorDeAlta::FaltaLaClave => {
                write!(f, "falta la clave de alta; uso: engram colmena unir <clave>.")
            }
            ErrorDeAlta::FaltaElPanel => write!(
                f,
                "falta la URL del panel; define ENGRAM_HIVE_PANEL_URL o pásala con --panel <url>."
            ),
            ErrorDeAlta::Panel(m) => write!(f, "{m}"),
            ErrorDeAlta::SinAleatorio => {
                write!(f, "el sistema no pudo generar la clave del nodo (sin aleatorios).")
            }
            ErrorDeAlta::SinRed(m) => write!(f, "no se pudo contactar con el panel: {m}"),
            ErrorDeAlta::ClaveRechazada(m) => write!(
                f,
                "el panel rechazó la clave de alta ({m}). ¿Está bien escrita, vigente y sin usar?"
            ),
            ErrorDeAlta::PanelCaido(e) => write!(
                f,
                "el panel de la colmena no respondió correctamente ({e}). Reinténtalo en un momento."
            ),
            ErrorDeAlta::RespuestaIncompleta => write!(
                f,
                "el panel respondió sin node_id/carnet; no se pudo dar de alta el nodo."
            ),
            ErrorDeAlta::Identidad(e) => {
                write!(f, "no se pudo guardar la identidad del nodo: {e}")
            }
        }
    }
}

impl std::error::Error for ErrorDeAlta {}

/// Da de alta el nodo: canjea `solicitud.clave` en el panel y guarda la identidad en `ruta`.
/// `ahora_ms` fecha el alta (`joined_at`); lo pone quien llama para que no haya un reloj oculto.
///
/// # Errors
/// [`ErrorDeAlta`]: faltan datos, transporte inseguro, panel inalcanzable, clave rechazada, panel
/// caído, respuesta incompleta o identidad inválida o no guardable. Con cualquiera de ellos NO se
/// escribe ni se toca el fichero de identidad.
pub fn dar_de_alta(
    solicitud: &SolicitudDeAlta<'_>,
    ruta: &Path,
    ahora_ms: i64,
) -> Result<Identidad, ErrorDeAlta> {
    if solicitud.clave.is_empty() {
        return Err(ErrorDeAlta::FaltaLaClave);
    }
    if solicitud.panel_url.is_empty() {
        return Err(ErrorDeAlta::FaltaElPanel);
    }
    // La URL (y su transporte) se comprueba antes de generar nada: la clave de alta no sale hacia
    // un panel en claro.
    let url = url_del_panel(solicitud.panel_url, RUTA_DEL_CANJE).map_err(ErrorDeAlta::Panel)?;
    let clave = ClavePrivadaEd25519::generar().map_err(|_| ErrorDeAlta::SinAleatorio)?;
    let (respuesta, datos) = canjear(solicitud, &clave, url)?;
    if !respuesta.es_exito() {
        // 4xx = la clave es el problema (mala, caducada, usada, revocada); el resto, el panel.
        // Distinguirlos evita que quien administra reescriba una clave buena porque el panel
        // estaba caído, y al revés.
        return Err(if (400..500).contains(&respuesta.estado) {
            ErrorDeAlta::ClaveRechazada(motivo_del_panel(&respuesta, datos.as_ref()))
        } else {
            ErrorDeAlta::PanelCaido(respuesta.estado)
        });
    }
    let texto = |c: &str| {
        datos
            .as_ref()
            .and_then(|d| d.campo(c))
            .and_then(Valor::como_texto)
            .filter(|t| !t.is_empty())
    };
    let (Some(node_id), Some(carnet)) = (texto("node_id"), texto("carnet")) else {
        return Err(ErrorDeAlta::RespuestaIncompleta);
    };
    // Un JWKS que no sea objeto no se guarda: se rellena en la primera renovación.
    let jwks = datos
        .as_ref()
        .and_then(|d| d.campo("panel_jwks"))
        .filter(|j| matches!(j, Valor::Objeto(_)))
        .cloned();
    let identidad = Identidad::nueva(node_id, solicitud.panel_url, clave, carnet, ahora_ms, jwks)
        .map_err(ErrorDeAlta::Identidad)?;
    identidad.guardar(ruta).map_err(ErrorDeAlta::Identidad)?;
    Ok(identidad)
}

/// El canje en sí: `POST` con `{clave, pubkey, nombre_dispositivo}`. La clave privada no viaja.
fn canjear(
    solicitud: &SolicitudDeAlta<'_>,
    clave: &ClavePrivadaEd25519,
    url: crate::red::Url,
) -> Result<(crate::red::http::Respuesta, Option<Valor>), ErrorDeAlta> {
    let mut cuerpo = objeto([
        ("clave", Valor::Texto(solicitud.clave.to_owned())),
        ("pubkey", Valor::Texto(clave.publica().a_pem())),
    ]);
    if let (Valor::Objeto(o), Some(n)) = (&mut cuerpo, solicitud.nombre_dispositivo) {
        o.insertar("nombre_dispositivo", Valor::Texto(n.to_owned()));
    }
    let serializado = escribir(&cuerpo).map_err(|e| ErrorDeAlta::SinRed(e.to_string()));
    // La copia de la clave de canje que queda en el documento se rellena con ceros (sin `unsafe`
    // no hay borrado garantizado, pero no se deja el texto esperando al asignador).
    if let Valor::Objeto(o) = &mut cuerpo {
        if let Some(Valor::Texto(t)) = o.obtener_mut("clave") {
            std::mem::take(t).into_bytes().fill(0);
        }
    }
    let peticion = Peticion::post(url, "application/json", serializado?.into_bytes())
        .map_err(|e| e.to_string());
    pedir_json(peticion, &opciones_con_secreto()).map_err(ErrorDeAlta::SinRed)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn solicitud<'a>(clave: &'a str, panel: &'a str) -> SolicitudDeAlta<'a> {
        SolicitudDeAlta {
            clave,
            panel_url: panel,
            nombre_dispositivo: None,
        }
    }

    fn ruta() -> std::path::PathBuf {
        std::env::temp_dir()
            .join(format!("alta-{}", std::process::id()))
            .join("hive-identity.json")
    }

    #[test]
    fn faltas_y_transporte_inseguro_no_escriben_nada() {
        let r = ruta();
        assert_eq!(
            dar_de_alta(&solicitud("", "https://panel.example"), &r, 0).unwrap_err(),
            ErrorDeAlta::FaltaLaClave
        );
        assert_eq!(
            dar_de_alta(&solicitud("k", ""), &r, 0).unwrap_err(),
            ErrorDeAlta::FaltaElPanel
        );
        // http:// hacia otra máquina: la clave de alta viajaría en claro.
        let e = dar_de_alta(&solicitud("k", "http://panel.example"), &r, 0).unwrap_err();
        match e {
            ErrorDeAlta::Panel(m) => assert!(m.contains("transporte inseguro"), "{m}"),
            otro => panic!("debía ser Panel: {otro:?}"),
        }
        assert!(!r.exists());
    }
}
