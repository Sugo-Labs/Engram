//! Dueño de «parar de verdad» y «arrancar de verdad» el demonio de la 5.0.
//!
//! Causa raíz que lo justifica: `servicio restart` decía «apagado limpiamente» y «daemon lanzado»
//! con el demonio viejo todavía vivo. «Aceptó `admin.shutdown`» no es «ha salido»: al cerrar rehace
//! aristas y purga sesiones, y durante esos segundos el demonio nuevo se encuentra al viejo, se
//! retira, y `status` dice «no responde». Y «lanzado» tampoco es «responde».
//!
//! Invariantes, que no se simplifican:
//! - Un demonio está parado cuando su tubería ya no contesta Y su proceso no vive; solo entonces se
//!   dice «apagado» y solo entonces se lanza otro.
//! - La ESPERA jamás mata al que aceptó el cierre y tarda en salir: tiene la base abierta. Se
//!   devuelve error y no se toca nada. (La única terminación por PID es la del cauce de petición
//!   de Windows, `pedir_parada`, cuando el demonio contesta al estado pero NO acepta el cierre;
//!   eso ocurre antes de esta espera.)
//! - Un demonio está arrancado cuando responde por su tubería; si no, la orden falla en vez de
//!   decir «lanzado».
//!
//! Quién se lo pide: [`Servicio::parar`](super::Servicio::parar) y
//! [`Servicio::arrancar`](super::Servicio::arrancar) (y con ellos `restart`, el actualizador, el
//! relevo y la consola); el actualizador y el desinstalador cuando paran por la tubería sin
//! servicio registrado. El cauce con el que se PIDE el cierre o el arranque sigue siendo de cada
//! sistema o de cada llamador; aquí solo vive la espera.
//!
//! Puerta pública: [`parar_de_verdad`], [`parar_por_tuberia`], [`arrancar_comprobado`].

use super::mensaje::Mensaje;
use super::sistema::{Espera, Sistema};
use crate::error::ErrorServicio;

/// Pide el cierre con `pedir` y espera a que el demonio haya SALIDO. Devuelve el mensaje de `pedir`
/// para que el llamador lo diga DESPUÉS de la espera (decir «apagado» antes era el fallo).
///
/// El PID se lee antes de pedir: tras dejar de contestar ya no hay a quién preguntárselo.
///
/// # Errors
///
/// Los de `pedir`; [`ErrorServicio::DemonioNoSalio`] si sigue vivo al vencer `espera` (esta
/// espera no le mata).
pub fn parar_de_verdad(
    sistema: &dyn Sistema,
    espera: Espera,
    pedir: &mut dyn FnMut() -> Result<Mensaje, ErrorServicio>,
) -> Result<Mensaje, ErrorServicio> {
    let pid = sistema.pid_del_demonio();
    let mensaje = pedir()?;
    if sistema.esperar_salida_del_demonio(pid, espera) {
        Ok(mensaje)
    } else {
        Err(ErrorServicio::DemonioNoSalio {
            segundos: espera.tope.as_secs(),
        })
    }
}

/// [`parar_de_verdad`] pidiendo el cierre limpio por la tubería (`admin.shutdown`, con `motivo` para
/// el registro del demonio). Si ya no contesta al pedírselo, la espera lo confirma.
///
/// # Errors
///
/// [`ErrorServicio::DemonioNoSalio`] si sigue vivo al vencer `espera`.
pub fn parar_por_tuberia(
    sistema: &dyn Sistema,
    espera: Espera,
    motivo: &str,
) -> Result<(), ErrorServicio> {
    parar_de_verdad(sistema, espera, &mut || {
        sistema.apagar_demonio(motivo);
        Ok(Mensaje::detalle("cierre pedido por la tubería"))
    })
    .map(|_| ())
}

/// Lanza con `lanzar` y espera a que el demonio nuevo RESPONDA. Devuelve el mensaje de `lanzar`
/// para decirlo solo si de verdad arrancó.
///
/// # Errors
///
/// Los de `lanzar`; [`ErrorServicio::DemonioNoResponde`] si no contesta al vencer `espera`.
pub fn arrancar_comprobado(
    sistema: &dyn Sistema,
    espera: Espera,
    lanzar: &mut dyn FnMut() -> Result<Mensaje, ErrorServicio>,
) -> Result<Mensaje, ErrorServicio> {
    let mensaje = lanzar()?;
    if sistema.esperar_respuesta_del_demonio(espera) {
        Ok(mensaje)
    } else {
        Err(ErrorServicio::DemonioNoResponde {
            segundos: espera.tope.as_secs(),
        })
    }
}
