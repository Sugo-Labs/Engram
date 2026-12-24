//! Dueño de «parar de verdad» y «arrancar de verdad» el demonio, por su tubería y igual en los tres
//! sistemas.
//!
//! Invariantes, que no se simplifican:
//! - Un demonio está parado cuando su tubería ya no contesta Y su proceso no vive; solo entonces se
//!   dice «apagado» y solo entonces se lanza otro: el viejo aún cierra la base tras callar.
//! - La ESPERA jamás mata al que aceptó el cierre y tarda en salir: tiene la base abierta. Solo
//!   `engram servicio stop` y `restart` terminan por PID, y solo al que ni acepta el cierre.
//! - Si una entrada de arranque propia supervisa al demonio (Linux y macOS) se quita antes de pedir
//!   el cierre: con ella, el supervisor lo relanzaría.
//! - Un demonio está arrancado cuando responde por su tubería.
//!
//! Puerta pública: [`parar`], [`arrancar`], [`AlNoCerrar`].

use super::contrato::EntradaDeArranque;
use super::mensaje::{Emisor, Mensaje};
use super::sistema::{pid_declarado, Cerrojo, Espera, Sistema};
use crate::error::ErrorServicio;

/// Qué hacer con el demonio que contesta pero no acepta el cierre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlNoCerrar {
    /// Solo esperar (instalador, actualizador y desinstalador).
    Esperar,
    /// Terminarlo por PID y decirlo (la orden expresa de la consola).
    TerminarPorPid,
}

/// Pide el cierre limpio, con `motivo` para el registro del demonio, y espera a que haya SALIDO.
/// `entrada` es la de arranque de la instalación, que se quita antes si es propia y supervisa; solo
/// eso se emite. Cómo se paró se devuelve, para quien quiera contarlo, cuando ya ha salido.
///
/// # Errors
///
/// [`ErrorServicio::DemonioNoSalio`] si sigue vivo al vencer `espera`. No poder quitar la entrada
/// se avisa y no es un error: el que cuenta es que no salga.
pub fn parar(
    sistema: &dyn Sistema,
    entrada: Option<&dyn EntradaDeArranque>,
    al_no_cerrar: AlNoCerrar,
    espera: Espera,
    motivo: &str,
    emitir: Emisor<'_>,
) -> Result<Mensaje, ErrorServicio> {
    // El PID se lee antes de pedir: tras dejar de contestar ya no hay a quién preguntárselo.
    let pid = sistema.pid_del_demonio();
    let mut retirada = false;
    if let Some(e) = entrada.filter(|e| e.supervisa()) {
        match e.retirar_obsoleta(sistema, emitir) {
            Ok(quitada) => retirada = quitada,
            Err(causa) => emitir(Mensaje::aviso(format!(
                "no se pudo quitar el arranque automático ({causa}); para quitarlo a mano: {}",
                e.como_quitarla_a_mano()
            ))),
        }
    }
    let dicho = if sistema.apagar_demonio(motivo) {
        Mensaje::exito("daemon apagado limpiamente (admin.shutdown).")
    } else if retirada && pid.is_some() {
        // El supervisor ya le mandó cerrar: matarlo ahora sería cortarle con la base abierta.
        Mensaje::exito("daemon detenido.")
    } else {
        terminado_o_ausente(sistema, al_no_cerrar)
    };
    if !sistema.esperar_salida_del_demonio(pid, espera) {
        return Err(ErrorServicio::DemonioNoSalio {
            segundos: espera.tope.as_secs(),
        });
    }
    Ok(dicho)
}

/// Lo que se hace y se cuenta cuando nadie aceptó el cierre.
fn terminado_o_ausente(sistema: &dyn Sistema, al_no_cerrar: AlNoCerrar) -> Mensaje {
    if al_no_cerrar == AlNoCerrar::TerminarPorPid {
        // Cómo se termina un proceso lo decide `crate::proceso`.
        if let Some(pid) = sistema.consultar_demonio().as_ref().and_then(pid_declarado) {
            if sistema.terminar_proceso(pid) {
                return Mensaje::aviso(format!(
                    "daemon terminado por PID {pid} (no respondió al apagado limpio)."
                ));
            }
        }
    }
    Mensaje::aviso("no había daemon en marcha que detener (o no respondió por IPC).")
}

/// Lanza el demonio por la tubería y espera a que RESPONDA. Con uno ya en marcha no lanza otro.
///
/// # Errors
///
/// [`ErrorServicio::SinArrancar`] si no se pudo lanzar (también en mantenimiento, con `cerrojo`
/// en [`Cerrojo::Respetar`]); [`ErrorServicio::DemonioNoResponde`] si no contesta a tiempo.
pub fn arrancar(
    sistema: &dyn Sistema,
    cerrojo: Cerrojo,
    emitir: Emisor<'_>,
) -> Result<(), ErrorServicio> {
    if sistema.consultar_demonio().is_some() {
        emitir(Mensaje::aviso(
            "el daemon ya estaba en marcha: no se lanza otro.",
        ));
        return Ok(());
    }
    sistema.lanzar_demonio(cerrojo)?;
    if !sistema.esperar_respuesta_del_demonio(Espera::ARRANQUE) {
        return Err(ErrorServicio::DemonioNoResponde {
            segundos: Espera::ARRANQUE.tope.as_secs(),
        });
    }
    emitir(Mensaje::exito("daemon lanzado."));
    Ok(())
}
