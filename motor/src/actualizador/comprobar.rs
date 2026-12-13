//! La comprobación de versión: UNA función que consulta el canal, decide «¿hay una versión mayor
//! que la instalada?» y deja constancia en la caché. La llaman tres: el demonio (en un hilo suyo
//! cuando el aviso de arranque ve la caché rancia), la orden `engram actualizar --comprobar` y el
//! propio flujo de actualizar (`consultar_anotando`). Ninguno lleva lógica propia: ni la comparación, ni
//! qué se anota en la caché, ni la exclusión.
//!
//! Qué hace con la caché ([`super::cache`], su dueño): una consulta con éxito anota la versión
//! publicada y borra el error; una fallida SOLO anota el error y renueva la hora, y conserva la
//! última versión conocida (R-1, D-450: un fallo de red de hoy no debe borrar un aviso que ya era
//! cierto). Un fallo de ESCRITURA de la caché no cambia el veredicto: la caché es una optimización
//! de cuándo volver a consultar, la siguiente comprobación lo reintentará.
//!
//! Exclusión: una [`Exclusion`] (bandera atómica) impide dos consultas a la vez en el mismo
//! proceso; la segunda no consulta y devuelve [`Resultado::EnCurso`] sin tocar la caché. La del
//! proceso es una sola ([`comprobar_del_proceso`]); las pruebas inyectan la suya ([`comprobar_con`]) para no
//! pisarse entre ellas. Entre procesos no hay cerrojo: el demonio es el único que consulta
//! solo y la consola lo hace a petición; dos a la vez son inocuas (la escritura de la caché es
//! atómica).
//!
//! Privacidad: la comprobación es la consulta del canal y nada más (sin cuerpo, sin cookies, sin
//! identificador); aquí no se añade nada a la petición.
//!
//! Puerta pública: [`comprobar_del_proceso`] (lo que llaman el demonio y la consola),
//! [`comprobar_con`] (con todo inyectado), [`consultar_anotando`] (la consulta con su anotación,
//! para el flujo de actualizar), [`Resultado`], [`Exclusion`].

use super::cache;
use super::canal::Canal;
use super::llavero::Llavero;
use super::manifiesto::ManifiestoVerificado;
use super::version::Version;
use crate::compat_js::ahora_ms;
use crate::config::Config;
use crate::red::http::Opciones;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Interruptor histórico que apaga la comprobación (y todos los avisos de arranque).
pub const INTERRUPTOR: &str = "ENGRAM_DISABLE_UPDATE_CHECK";

/// ¿Está apagada la comprobación? Único dueño de cómo se lee [`INTERRUPTOR`] (auditoría 09/12,
/// M3-09): con la semántica de [`Config::booleano`] (sin distinguir mayúsculas ni espacios), que es
/// la que declara el catálogo; antes la comprobación y el aviso de arranque lo leían a mano y con
/// `TRUE` uno se apagaba y el otro no.
#[must_use]
pub fn desactivada(config: &Config) -> bool {
    config.booleano(INTERRUPTOR, false)
}

/// Veredicto de una comprobación.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resultado {
    /// La última release publicada no es mayor que la instalada.
    AlDia,
    /// Hay una release mayor que la instalada.
    HayNueva(Version),
    /// No se pudo saber (red, firma, manifiesto, llavero, interruptor apagado...). El motivo es
    /// una línea legible; lo anotado en la caché es el mismo texto.
    NoSePudo(String),
    /// Ya había otra comprobación en curso en este proceso: esta no ha consultado ni anotado nada.
    EnCurso,
}

/// Bandera de «hay una consulta en vuelo». Un solo dueño de la regla de exclusión; la toma un
/// guardián que la suelta al soltarse, también si la consulta entra en pánico.
#[derive(Debug, Default)]
pub struct Exclusion(AtomicBool);

impl Exclusion {
    /// Una bandera libre.
    pub const fn nueva() -> Exclusion {
        Exclusion(AtomicBool::new(false))
    }

    /// La toma si estaba libre; `None` si otro la tiene. `Acquire` al tomarla y `Release` al
    /// soltarla: lo que escribió la consulta anterior (la caché) es visible para la siguiente.
    pub(crate) fn tomar(&self) -> Option<Guardian<'_>> {
        self.0
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .ok()
            .map(|_| Guardian(&self.0))
    }
}

/// Suelta la bandera al salir de ámbito.
pub(crate) struct Guardian<'a>(&'a AtomicBool);

impl Drop for Guardian<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// La exclusión del proceso: una sola para el demonio, la consola y el flujo.
static DEL_PROCESO: Exclusion = Exclusion::nueva();

/// Anota el fallo en la caché y devuelve su motivo. Un solo sitio para los fallos de cualquier
/// etapa (llavero, versión propia, canal) y de cualquier llamador (comprobación o flujo).
fn anotar_fallo(ruta_cache: &Path, ahora: i64, actual: Option<Version>, motivo: String) -> String {
    // El fallo de escritura no cambia el veredicto (ver la cabecera del módulo).
    let _ = cache::registrar_fallo(ruta_cache, ahora, actual, &motivo);
    motivo
}

/// [`anotar_fallo`] como veredicto de la comprobación.
fn fallar(ruta_cache: &Path, ahora: i64, actual: Option<Version>, motivo: String) -> Resultado {
    Resultado::NoSePudo(anotar_fallo(ruta_cache, ahora, actual, motivo))
}

/// Comprueba con TODO inyectado: canal, llavero, opciones de red, ruta de la caché, versión
/// instalada, instante y exclusión. Es la función única; [`comprobar_del_proceso`] solo arma lo
/// del proceso real.
pub fn comprobar_con(
    exclusion: &Exclusion,
    canal: &Canal,
    llavero: &Llavero,
    opciones: &Opciones,
    ruta_cache: &Path,
    actual: Version,
    ahora: i64,
) -> Resultado {
    let Some(_turno) = exclusion.tomar() else {
        return Resultado::EnCurso;
    };
    match consultar_anotando(canal, llavero, opciones, ruta_cache, actual, ahora) {
        // «Mayor» con el comparador único: un texto nunca decide si hay versión nueva.
        Ok(verificado) => match verificado.manifiesto().version() {
            publicada if publicada > actual => Resultado::HayNueva(publicada),
            _ => Resultado::AlDia,
        },
        Err(motivo) => Resultado::NoSePudo(motivo),
    }
}

/// Consulta el canal y deja constancia en la caché con la regla de este módulo (éxito: versión
/// publicada y sin error; fallo: solo el error). Es la consulta que comparten la comprobación y el
/// flujo de actualizar, que necesita el manifiesto entero y no solo el veredicto: así la regla de
/// qué se anota tiene un solo dueño. No toma la exclusión: el flujo ya va bajo el cerrojo de la
/// instalación.
///
/// # Errors
/// El motivo legible del fallo de la consulta (el mismo texto que queda anotado).
pub fn consultar_anotando(
    canal: &Canal,
    llavero: &Llavero,
    opciones: &Opciones,
    ruta_cache: &Path,
    actual: Version,
    ahora: i64,
) -> Result<ManifiestoVerificado, String> {
    match canal.consultar(llavero, opciones) {
        Ok(verificado) => {
            let publicada = verificado.manifiesto().version();
            // El fallo de escritura no cambia el veredicto (ver la cabecera del módulo).
            let _ = cache::registrar_exito(ruta_cache, ahora, Some(actual), publicada);
            Ok(verificado)
        }
        Err(e) => Err(anotar_fallo(ruta_cache, ahora, Some(actual), e.to_string())),
    }
}

/// La comprobación del proceso en marcha: canal del proceso ([`Canal::del_proceso`]), llavero del
/// proceso ([`Llavero::del_proceso`], el de producción en el producto), versión de ESTE ejecutable, reloj del sistema y la exclusión del proceso. La llaman
/// el demonio (en un hilo) y la consola.
///
/// Con `ENGRAM_DISABLE_UPDATE_CHECK` activo (ver [`desactivada`]) no abre la
/// red ni toca la caché: devuelve [`Resultado::NoSePudo`] con ese motivo. También rige para la
/// consulta explícita de la consola (R-12: Node la hacía a pesar del interruptor desde la
/// extensión).
pub fn comprobar_del_proceso(config: &Config, ruta_cache: &Path) -> Resultado {
    if desactivada(config) {
        return Resultado::NoSePudo(format!("la comprobación está desactivada ({INTERRUPTOR})"));
    }
    let ahora = ahora_ms();
    let actual = match Version::del_ejecutable() {
        Ok(v) => v,
        Err(e) => return fallar(ruta_cache, ahora, None, e.to_string()),
    };
    let canal = match Canal::del_proceso(config) {
        Ok(c) => c,
        Err(e) => return fallar(ruta_cache, ahora, Some(actual), e.to_string()),
    };
    // Un llavero inaceptable es un fallo más (cerrado): se anota y se dice.
    let llavero = match Llavero::del_proceso(config) {
        Ok(l) => l,
        Err(e) => return fallar(ruta_cache, ahora, Some(actual), e.to_string()),
    };
    comprobar_con(
        &DEL_PROCESO,
        &canal,
        &llavero,
        &Opciones::default(),
        ruta_cache,
        actual,
        ahora,
    )
}
