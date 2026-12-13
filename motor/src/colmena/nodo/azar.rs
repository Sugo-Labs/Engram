//! El azar del nodo: quién lo da y qué se saca de él.
//!
//! El núcleo es puro, así que no abre el generador del sistema: lo recibe por [`FuenteDeAzar`]
//! (en producción, [`AzarCriptografico`]; en las pruebas, bytes fijos). Este módulo es también el
//! ÚNICO sitio donde esos bytes se convierten en lo que el nodo necesita (identificador de
//! pregunta, secreto de la pregunta, sesión y claves X25519 de sesión), para que ninguna otra
//! pieza decida cómo se fabrica un secreto.

use crate::cifra::{bytes_aleatorios, uuid_v4_desde_bytes, ClavePrivadaX25519};
use crate::colmena::rele::sesion::ClavesDeSesion;
use crate::colmena::rele::suite::SecretoDePregunta;
use crate::colmena::rele::trama::SesionId;

/// Quien da bytes aleatorios al núcleo del nodo.
pub trait FuenteDeAzar {
    /// Rellena `destino` con bytes impredecibles. `false` si no pudo (el llamante falla cerrado:
    /// nunca se sustituye por datos de baja calidad).
    fn rellenar(&mut self, destino: &mut [u8]) -> bool;
}

/// El generador criptográfico del sistema operativo.
#[derive(Debug, Clone, Copy, Default)]
pub struct AzarCriptografico;

impl FuenteDeAzar for AzarCriptografico {
    fn rellenar(&mut self, destino: &mut [u8]) -> bool {
        match bytes_aleatorios(destino.len()) {
            Ok(bytes) => {
                destino.copy_from_slice(&bytes);
                true
            }
            Err(_) => false,
        }
    }
}

fn bytes<const N: usize>(azar: &mut dyn FuenteDeAzar) -> Option<[u8; N]> {
    let mut b = [0u8; N];
    azar.rellenar(&mut b).then_some(b)
}

/// Un `ask_id` nuevo (UUID v4).
pub(super) fn ask_id_nuevo(azar: &mut dyn FuenteDeAzar) -> Option<String> {
    bytes::<16>(azar).map(uuid_v4_desde_bytes)
}

/// El secreto `t` de una pregunta nueva.
pub(super) fn secreto_nuevo(azar: &mut dyn FuenteDeAzar) -> Option<SecretoDePregunta> {
    bytes::<32>(azar).map(SecretoDePregunta::desde_bytes)
}

/// Una sesión nueva: 16 bytes aleatorios.
pub(super) fn sesion_nueva(azar: &mut dyn FuenteDeAzar) -> Option<SesionId> {
    bytes::<16>(azar).map(SesionId::desde_bytes)
}

/// Las dos claves X25519 de una sesión, nuevas (la «estática» de Noise tampoco se reutiliza).
pub(super) fn claves_de_sesion(azar: &mut dyn FuenteDeAzar) -> Option<ClavesDeSesion> {
    let estatica = bytes::<32>(azar)?;
    let efimera = bytes::<32>(azar)?;
    Some(ClavesDeSesion {
        estatica: ClavePrivadaX25519::desde_bytes(estatica),
        efimera: ClavePrivadaX25519::desde_bytes(efimera),
    })
}
