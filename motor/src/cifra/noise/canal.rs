//! Canal de transporte tras el apretón: un estado de cifrado por sentido, datos asociados vacíos y
//! nonce implícito por contador. Un mensaje perdido, duplicado o fuera de orden no descifra.

use std::fmt;

use super::simetrico::EstadoCifrado;
use super::MAX_MENSAJE_NOISE;
use crate::error::ErrorNoise;

/// Longitud de la etiqueta de ChaCha20-Poly1305.
const ETIQUETA: usize = 16;

/// Canal cifrado en los dos sentidos. Tras cualquier error queda inservible en los dos (la sesión
/// que lo usa debe abortar: seguir tras una etiqueta mala daría por buena una transcripción rota).
pub struct CanalNoise {
    envio: EstadoCifrado,
    recepcion: EstadoCifrado,
    roto: bool,
}

/// Sin claves ni contadores.
impl fmt::Debug for CanalNoise {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CanalNoise(roto: {})", self.roto)
    }
}

impl CanalNoise {
    /// Canal que envía con `envio` y recibe con `recepcion` (el reparto por rol es del apretón).
    pub(super) fn nuevo(envio: EstadoCifrado, recepcion: EstadoCifrado) -> CanalNoise {
        CanalNoise {
            envio,
            recepcion,
            roto: false,
        }
    }

    /// Canal con claves y contadores elegidos: solo para probar el agotamiento de nonces.
    #[cfg(test)]
    pub(super) fn de_prueba(envio: ([u8; 32], u64), recepcion: ([u8; 32], u64)) -> CanalNoise {
        CanalNoise::nuevo(
            EstadoCifrado::de_prueba(envio.0, envio.1),
            EstadoCifrado::de_prueba(recepcion.0, recepcion.1),
        )
    }

    /// Cifra el siguiente mensaje de este sentido (datos asociados vacíos).
    ///
    /// # Errors
    /// [`ErrorNoise::FueraDeTurno`] si el canal ya falló; [`ErrorNoise::MensajeLargo`] si el
    /// cifrado pasaría de [`MAX_MENSAJE_NOISE`]; [`ErrorNoise::NoncesAgotados`] al llegar al nonce
    /// reservado. Tras cualquier error el canal queda inservible.
    pub fn cifrar(&mut self, texto: &[u8]) -> Result<Vec<u8>, ErrorNoise> {
        let resultado = if self.roto {
            Err(ErrorNoise::FueraDeTurno)
        } else if texto.len() > MAX_MENSAJE_NOISE - ETIQUETA {
            Err(ErrorNoise::MensajeLargo)
        } else {
            self.envio.cifrar(b"", texto)
        };
        self.vigilar(resultado)
    }

    /// Descifra el siguiente mensaje del otro sentido.
    ///
    /// # Errors
    /// [`ErrorNoise::FueraDeTurno`] si el canal ya falló; [`ErrorNoise::MensajeLargo`],
    /// [`ErrorNoise::MensajeCorto`] o [`ErrorNoise::Etiqueta`] si el mensaje no vale;
    /// [`ErrorNoise::NoncesAgotados`] al llegar al nonce reservado. Tras cualquier error el canal
    /// queda inservible.
    pub fn descifrar(&mut self, cifrado: &[u8]) -> Result<Vec<u8>, ErrorNoise> {
        let resultado = if self.roto {
            Err(ErrorNoise::FueraDeTurno)
        } else if cifrado.len() > MAX_MENSAJE_NOISE {
            Err(ErrorNoise::MensajeLargo)
        } else {
            self.recepcion.descifrar(b"", cifrado)
        };
        self.vigilar(resultado)
    }

    /// Un error rompe el canal para siempre.
    fn vigilar(&mut self, resultado: Result<Vec<u8>, ErrorNoise>) -> Result<Vec<u8>, ErrorNoise> {
        if resultado.is_err() {
            self.roto = true;
        }
        resultado
    }
}
