//! Reloj de toques («toque en el hombro»): la LÓGICA de qué vence y cuándo toca
//! despertar. Porte de `src/daemon/reloj-toques.js` (`rearmar`, `#disparar`, `#entregar`).
//!
//! Despierta a una sesión de IDE a una hora dada. Dos orígenes comparten el mecanismo (una
//! pendiente con `wake_origin`): `usuario` (una pendiente con hora creada con `wake`: el toque se
//! entrega UNA vez y la pendiente sigue viva hasta su `pending done`) y `limite` (señal efímera
//! del propio sistema cuando una sesión se corta por el límite de uso: se borra al entregarse).
//!
//! Este módulo no tiene hilos ni lee el reloj: recibe `ahora`, la base y a quién entregar, y dice
//! cuánto esperar ([`Reloj::retardo`]) o entrega lo vencido ([`Reloj::disparar`]). El temporizador
//! que lo dispara es el del demonio (`super::toques`). Reglas que conserva, con su porqué:
//!
//! - UN solo armado, a la próxima hora (sin sondeo: un demonio que vive semanas no debe despertar
//!   cada minuto para mirar una tabla casi siempre vacía). El retardo se acota a 2^31-1 ms como
//!   `setTimeout`: si se acota, el disparo no encuentra nada y el rearmado retoma lo que falta.
//! - Filas APARCADAS: las vencidas que no se pudieron entregar (sin oído, ya avisadas, conexión
//!   rota). Sin ellas la fila vencida sería siempre la primera y el reloj se rearmaría a «ya» una
//!   y otra vez (bucle caliente). Salen solas al entregarse o al desaparecer la fila.
//! - Un límite vencido hace más de un día está caducado (la sesión no volvió y despertar a otra
//!   por el límite de ayer es ruido): se borra sin entregar.
//! - Candado «ya avisada» compartido con el latido del prompt (`ruta_aviso_de_pendiente`): si la
//!   sesión ya recibió el aviso por el otro camino, un toque más sería ruido. Un fallo al
//!   sellarlo no bloquea el aviso (peor caso: se repite una vez).
//!
//! La señal de límite (`programarLimite`) vive en `programar`: llega con el evento `toque-limite`.
//!
//! Puerta pública: [`Reloj`], [`Destinos`], [`Entrega`], [`Disparo`], [`HORIZONTE_LIMITE_MS`],
//! [`SenalDeLimite`], [`Programacion`], [`Ignorada`].

use super::oidos::{Oido, RegistroOidos};
use crate::almacen::id::IdMemoria;
use crate::almacen::memorias::borrar;
use crate::almacen::modelo::PendienteVencida;
use crate::almacen::nombres_proyecto::NombresDeProyecto;
use crate::almacen::pendientes::{despertares_vencidos, limpiar_despertar, proximo_despertar};
use crate::compat_js::ZonaHoraria;
use crate::error::ErrorAlmacen;
use crate::formato::agenda::render_vencida;
use crate::herramientas::contexto::Base;
use crate::hooks::cerrojo::{ruta_aviso_de_pendiente, sellar_cerrojo};
use crate::sincro::bloquear;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

/// Horizonte del límite de uso (24 h): una reposición más lejana no es un límite de uso y un
/// límite vencido hace más que esto está caducado. Dueño único (lo usa también `hook.event`).
pub const HORIZONTE_LIMITE_MS: i64 = 24 * 60 * 60 * 1000;

/// Retardo máximo de un armado: el de `setTimeout` (entero de 32 bits con signo).
const MAX_RETARDO_MS: i64 = 2_147_483_647;

/// Origen de las señales efímeras del límite de uso.
const ORIGEN_LIMITE: &str = "limite";

/// A quién se entrega un toque: el registro de oídos en el demonio; un doble en las pruebas.
pub trait Destinos {
    /// Un destinatario encontrado.
    type Destino;
    /// El oído de esa sesión o, si no hay, el más reciente del proyecto.
    fn buscar(&self, session_id: Option<&str>, scope: Option<&str>) -> Option<Self::Destino>;
    /// La sesión del destinatario (la del candado «ya avisada»).
    fn sesion<'d>(&self, d: &'d Self::Destino) -> &'d str;
    /// Empuja el aviso; dice si se pudo escribir.
    fn entregar(&self, d: &Self::Destino, texto: &str, id: IdMemoria) -> bool;
}

/// El registro de oídos como destino, con un tope a la escritura (un oído que no lee no puede
/// bloquear al reloj).
pub struct OidosConLimite<'a> {
    /// Los oídos vivos.
    pub oidos: &'a RegistroOidos,
    /// Los nombres de proyecto unidos: el aviso puede llevar otro nombre que el del oído.
    pub nombres: NombresDeProyecto,
    /// Tope de cada entrega.
    pub limite: Duration,
}

impl Destinos for OidosConLimite<'_> {
    type Destino = Oido;
    fn buscar(&self, session_id: Option<&str>, scope: Option<&str>) -> Option<Oido> {
        self.oidos.buscar(session_id, scope, &self.nombres)
    }
    fn sesion<'d>(&self, d: &'d Oido) -> &'d str {
        &d.session_id
    }
    fn entregar(&self, d: &Oido, texto: &str, id: IdMemoria) -> bool {
        self.oidos.entregar(d, texto, id.a_json(), self.limite)
    }
}

/// Lo que un disparo necesita del entorno.
pub struct Entrega<'a> {
    /// Carpeta de los candados «ya avisada» (`os.tmpdir()` de Node).
    pub cerrojos: &'a Path,
    /// Zona del aviso del límite («se repuso a las HH:MM»).
    pub zona: ZonaHoraria,
}

/// Recuento de un disparo (para el registro y las pruebas).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Disparo {
    /// Entregadas a un oído.
    pub entregadas: usize,
    /// Límites caducados, borrados sin entregar.
    pub caducadas: usize,
    /// Sin destinatario disponible: aparcadas.
    pub aparcadas: usize,
}

/// El estado propio del reloj: las filas aparcadas. Todo lo demás vive en la base.
#[derive(Default)]
pub struct Reloj {
    aparcadas: Mutex<HashSet<IdMemoria>>,
    /// Instantes de las señales de límite NUEVAS por sesión, para la cuota de la ventana móvil.
    programaciones: Mutex<HashMap<String, Vec<i64>>>,
}

impl Reloj {
    /// Reloj sin nada aparcado.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cuánto esperar hasta el próximo disparo (`rearmar`): 0 si hay una vencida que aún no se
    /// intentó; si no, hasta la próxima hora de despertar (acotado a 2^31-1 ms); `None` si no hay
    /// ninguna.
    ///
    /// # Errors
    /// El del almacén.
    pub fn retardo<B: Base>(&self, base: &B, ahora: i64) -> Result<Option<i64>, ErrorAlmacen> {
        let aparcadas = bloquear(&self.aparcadas).clone();
        base.con(|a| {
            a.leer(|l| {
                if despertares_vencidos(l, ahora)?
                    .iter()
                    .any(|f| !aparcadas.contains(&f.id))
                {
                    return Ok(Some(0));
                }
                Ok(proximo_despertar(l, Some(ahora))?
                    .map(|s| (s.due_at.saturating_sub(ahora)).min(MAX_RETARDO_MS)))
            })
        })
    }

    /// Intenta entregar todo lo vencido (`#disparar`). Una fila sin destinatario se APARCA y se
    /// deja como está: aflorará en el siguiente prompt y, si luego se registra un oído, el
    /// reintento por alta la entregará. Un error corta el disparo (como el `try` de Node) y lo
    /// registra quien llama.
    ///
    /// # Errors
    /// El del almacén; `Invalid time value` si el aviso de una fila no se puede fechar.
    pub fn disparar<B: Base, D: Destinos>(
        &self,
        base: &B,
        destinos: &D,
        ahora: i64,
        entrega: &Entrega<'_>,
    ) -> Result<Disparo, ErrorAlmacen> {
        let vencidas = base.con(|a| a.leer(|l| despertares_vencidos(l, ahora)))?;
        // Se trabaja sobre una copia: entregar escribe por una conexión con tope y no debe tener
        // tomado el cerrojo que consulta `retardo` desde las herramientas.
        let mut aparcadas = bloquear(&self.aparcadas).clone();
        aparcadas.retain(|id| vencidas.iter().any(|f| f.id == *id));
        let mut d = Disparo::default();
        let resultado = (|| {
            for fila in &vencidas {
                let limite = fila.wake_origin.as_deref() == Some(ORIGEN_LIMITE);
                if limite && ahora.saturating_sub(fila.due_at) > HORIZONTE_LIMITE_MS {
                    base.con(|a| a.escribir(|t| borrar(t, fila.id)))?;
                    aparcadas.remove(&fila.id);
                    d.caducadas += 1;
                    continue;
                }
                if entregar(base, destinos, fila, ahora, entrega)? {
                    aparcadas.remove(&fila.id);
                    d.entregadas += 1;
                } else {
                    aparcadas.insert(fila.id);
                    d.aparcadas += 1;
                }
            }
            Ok(d)
        })();
        *bloquear(&self.aparcadas) = aparcadas;
        resultado
    }
}

/// Entrega UNA fila vencida a su oído (`#entregar`); dice si se entregó.
fn entregar<B: Base, D: Destinos>(
    base: &B,
    destinos: &D,
    fila: &PendienteVencida,
    ahora: i64,
    entrega: &Entrega<'_>,
) -> Result<bool, ErrorAlmacen> {
    let Some(destino) =
        destinos.buscar(fila.wake_session.as_deref(), fila.project_scope.as_deref())
    else {
        return Ok(false);
    };
    let candado =
        ruta_aviso_de_pendiente(destinos.sesion(&destino), fila.id.valor(), entrega.cerrojos);
    if candado.exists() {
        return Ok(false);
    }
    let Some(texto) = render_vencida(fila, entrega.zona) else {
        return Err(ErrorAlmacen::regla("Invalid time value"));
    };
    if !destinos.entregar(&destino, &texto, fila.id) {
        return Ok(false);
    }
    sellar_cerrojo(&candado, ahora);
    // `limite` es efímera: se borra. `usuario` sigue siendo una pendiente (se cierra con
    // `pending done`) pero deja de despertar: un toque se entrega UNA sola vez.
    if fila.wake_origin.as_deref() == Some(ORIGEN_LIMITE) {
        base.con(|a| a.escribir(|t| borrar(t, fila.id)))?;
    } else {
        base.con(|a| a.escribir(|t| limpiar_despertar(t, fila.id)))?;
    }
    Ok(true)
}

mod programar;
pub use programar::{Ignorada, Programacion, SenalDeLimite};

#[cfg(test)]
mod diferencial;
#[cfg(test)]
mod pruebas;
