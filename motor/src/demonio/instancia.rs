//! Instancia única: el enlace del punto de conexión ES el cerrojo.
//!
//! Porte de `_bind`, `_pingExistente` y compañía de `servidor.js` (sección 1.2 de la
//! especificación). Si abrir el extremo falla por estar ocupado, se averigua POR QUIÉN con el
//! mismo saludo mutuo, haciendo de CLIENTE contra el ocupante con el testigo que hay en disco
//! (y sin escribirlo jamás):
//!
//! - `Vivo`: el ocupante devolvió una prueba válida con nuestro testigo, es un demonio propio:
//!   `YaCorriendo` (salida con código 0, no es una avería: otro ya hace el trabajo).
//! - `Ajeno`: conectó pero no probó el testigo (prueba inválida, error, mudo, sin testigo en
//!   disco): `EndpointAjeno`. NO se toca su socket: podría ser hostil o de otro usuario.
//! - `Huerfano`: no se pudo conectar y nadie escucha de verdad (restos de un fallo previo).
//!   En Unix se borra el socket y se reintenta UNA vez; en Windows no hay restos que reciclar
//!   (la tubería desaparece con su dueño), así que un «ocupado» sin nadie al otro lado es una
//!   carrera y se trata como `YaCorriendo` (conservador, como Node).
//!
//! Mejora sobre Node (rareza R-11, decisión D-53): allí cualquier fallo antes de conectar contaba
//! como huérfano, incluso un tiempo agotado; con un demonio vivo muy ocupado (cola de conexiones
//! llena) el segundo demonio borraba el socket del primero y levantaba otro. Aquí solo se
//! recicla un socket cuando conectar da «rechazado» o «no existe» (ver `nadie_escucha`).
//!
//! El segundo demonio NO llega a escribir el testigo ni a abrir nada: el testigo del primero
//! queda intacto.
//!
//! Puerta pública: [`enlazar`].

use super::registro::Registro;
use crate::compat_js::recortar_js;
use crate::error::ErrorDemonio;
use crate::lectura_acotada::leer_texto_laxo;
use crate::tuberia::saludo::TOPE_TESTIGO;
use crate::tuberia::sesion::{Sesion, TipoCliente};
use crate::tuberia::transporte::{nadie_escucha, Conexion, ErrorEscucha, Escucha};
use std::path::Path;
use std::sync::mpsc::sync_channel;
use std::time::{Duration, Instant};

/// Tiempo que se da al ocupante para completar el saludo del sondeo (1,5 s, como Node).
const TIEMPO_SONDEO: Duration = Duration::from_millis(1_500);

/// Quién ocupa el extremo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Veredicto {
    Vivo,
    Ajeno,
    Huerfano,
}

/// Abre el punto de conexión de esta instancia aplicando la política de instancia única.
///
/// # Errors
///
/// [`ErrorDemonio::YaCorriendo`] si ya hay un demonio propio vivo; [`ErrorDemonio::EndpointAjeno`]
/// si el extremo lo ocupa otro proceso; [`ErrorDemonio::Arranque`] si el extremo no se puede abrir
/// por otra causa.
pub fn enlazar(
    extremo: &str,
    ruta_testigo: &Path,
    registro: &Registro,
) -> Result<Escucha, ErrorDemonio> {
    match Escucha::abrir(extremo) {
        Ok(escucha) => return Ok(escucha),
        Err(ErrorEscucha::Otro(m)) => return Err(ErrorDemonio::Arranque(m)),
        Err(ErrorEscucha::Ocupado(_)) => {}
    }
    match sondear(extremo, ruta_testigo) {
        Veredicto::Vivo => Err(ya_corriendo(extremo)),
        Veredicto::Ajeno => Err(ErrorDemonio::EndpointAjeno(format!(
            "endpoint {extremo} ocupado por un proceso no reconocido (no probó el token): no se toca su socket — revísalo a mano"
        ))),
        Veredicto::Huerfano if cfg!(windows) => Err(ya_corriendo(extremo)),
        Veredicto::Huerfano => {
            registro.escribir(
                "[engramd] socket huérfano detectado (nadie responde) → unlink y reintento",
            );
            // Ya no está o no se puede borrar: el reintento de abajo lo dirá.
            let _ = std::fs::remove_file(extremo);
            Escucha::abrir(extremo).map_err(|e| match e {
                ErrorEscucha::Ocupado(m) | ErrorEscucha::Otro(m) => ErrorDemonio::Arranque(m),
            })
        }
    }
}

fn ya_corriendo(extremo: &str) -> ErrorDemonio {
    ErrorDemonio::YaCorriendo(format!("ya hay un daemon en {extremo}"))
}

/// Testigo que dejó el ocupante en disco (recortado), o vacío si no hay.
fn testigo_existente(ruta: &Path) -> String {
    leer_texto_laxo(ruta, TOPE_TESTIGO)
        .map(|t| recortar_js(&t).to_string())
        .unwrap_or_default()
}

/// Sondea al ocupante del extremo como CLIENTE del saludo mutuo. Reutiliza `Sesion::establecer`,
/// que ya verifica `proof_s` antes de dar la conexión por buena: es exactamente lo que hace el
/// sondeo de Node a mano.
fn sondear(extremo: &str, ruta_testigo: &Path) -> Veredicto {
    let Ok(conexion) = Conexion::abrir(extremo, Instant::now() + TIEMPO_SONDEO) else {
        return if nadie_escucha(extremo) {
            Veredicto::Huerfano
        } else {
            Veredicto::Ajeno
        };
    };
    let testigo = testigo_existente(ruta_testigo);
    if testigo.is_empty() {
        // Sin testigo no se puede probar nada: quien está ahí no es demostrablemente nuestro.
        conexion.cerrar();
        return Veredicto::Ajeno;
    }
    // Capacidad 1: el sondeo cierra en cuanto saluda y no lee avisos; lo que no quepa se descarta.
    let (avisos, _no_se_leen) = sync_channel(1);
    match Sesion::establecer(conexion, &testigo, TipoCliente::Cli, TIEMPO_SONDEO, avisos) {
        Ok(sesion) => {
            sesion.cerrar();
            Veredicto::Vivo
        }
        // Cualquier fallo del saludo (prueba inválida, error, mudo, otro protocolo): ajeno.
        Err(_) => Veredicto::Ajeno,
    }
}
