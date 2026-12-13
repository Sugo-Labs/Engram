//! Apretón de manos XX: único dueño de las fichas del patrón, del turno de cada rol y de qué par
//! de claves entra en cada acuerdo.
//!
//! ```text
//! XX:
//!   -> e
//!   <- e, ee, s, es
//!   -> s, se
//! ```

use std::fmt;

use super::super::{ClavePrivadaX25519, ClavePublicaX25519};
use super::canal::CanalNoise;
use super::simetrico::EstadoSimetrico;
use super::{MAX_MENSAJE_NOISE, NOMBRE_NOISE_XX};
use crate::error::ErrorNoise;

/// Lado del apretón. El iniciador escribe el primer mensaje.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RolNoise {
    /// Quien abre: escribe los mensajes 1 y 3 y lee el 2.
    Iniciador,
    /// Quien contesta: lee los mensajes 1 y 3 y escribe el 2.
    Respondedor,
}

/// Una clave del par de un extremo.
#[derive(Debug, Clone, Copy)]
enum Clave {
    Efimera,
    Estatica,
}

/// Ficha de un mensaje. `Acuerdo(x, y)` es la ficha de dos letras: `x` es la clave del INICIADOR
/// e `y` la del RESPONDEDOR (`es` = efímera del iniciador con estática del respondedor), de modo
/// que cada lado toma la suya como local y la otra como remota con una sola regla.
#[derive(Debug, Clone, Copy)]
enum Ficha {
    E,
    S,
    Acuerdo(Clave, Clave),
}

const EE: Ficha = Ficha::Acuerdo(Clave::Efimera, Clave::Efimera);
const ES: Ficha = Ficha::Acuerdo(Clave::Efimera, Clave::Estatica);
const SE: Ficha = Ficha::Acuerdo(Clave::Estatica, Clave::Efimera);

/// Las fichas de los tres mensajes; los pares los escribe el iniciador y los impares el
/// respondedor.
const PATRON: [&[Ficha]; 3] = [&[Ficha::E], &[Ficha::E, EE, Ficha::S, ES], &[Ficha::S, SE]];

/// Por dónde va el apretón.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fase {
    /// Toca el mensaje de ese índice de [`PATRON`].
    Mensaje(usize),
    /// Los tres mensajes están hechos: solo queda `terminar`.
    Hecho,
    /// Falló algo: el apretón no sirve para nada más.
    Roto,
}

/// Lo leído de un mensaje del apretón.
pub struct LeidoDelApreton {
    /// La carga en claro.
    pub carga: Vec<u8>,
    /// El `h` vigente tras las fichas y ANTES de descifrar la carga: lo que firmó el otro extremo.
    pub hash_previo: [u8; 32],
}

/// Sin la carga: puede llevar secretos de quien usa el núcleo.
impl fmt::Debug for LeidoDelApreton {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LeidoDelApreton({} bytes de carga)", self.carga.len())
    }
}

/// Un apretón XX en curso, de un solo uso.
pub struct ApretonXX {
    rol: RolNoise,
    simetrico: EstadoSimetrico,
    estatica: ClavePrivadaX25519,
    efimera: ClavePrivadaX25519,
    /// Efímera y estática del otro extremo, según llegan.
    remota_efimera: Option<ClavePublicaX25519>,
    remota_estatica: Option<ClavePublicaX25519>,
    fase: Fase,
}

/// Sin claves ni hashes.
impl fmt::Debug for ApretonXX {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ApretonXX({:?}, {:?})", self.rol, self.fase)
    }
}

impl ApretonXX {
    /// Apretón nuevo para `rol`, con el `prologo` que los dos extremos calculan por su cuenta (si
    /// difiere en un bit, el mensaje 2 no descifra).
    ///
    /// Claves inyectadas: en producción salen de [`ClavePrivadaX25519::generar`] (nuevas en cada
    /// apretón: una efímera repetida rompe el secreto hacia delante); en las pruebas, fijas.
    pub fn nuevo(
        rol: RolNoise,
        prologo: &[u8],
        estatica: ClavePrivadaX25519,
        efimera: ClavePrivadaX25519,
    ) -> ApretonXX {
        ApretonXX {
            rol,
            simetrico: EstadoSimetrico::nuevo(NOMBRE_NOISE_XX, prologo),
            estatica,
            efimera,
            remota_efimera: None,
            remota_estatica: None,
            fase: Fase::Mensaje(0),
        }
    }

    /// Escribe el siguiente mensaje que toca a este rol. `carga` recibe el `h` vigente TRAS las
    /// fichas y ANTES de cifrar la carga (es lo que se firma) y devuelve la carga en claro.
    ///
    /// # Errors
    /// [`ErrorNoise::FueraDeTurno`] si no toca escribir; [`ErrorNoise::SecretoNulo`] si el otro
    /// extremo mandó un punto de orden pequeño; [`ErrorNoise::MensajeLargo`] si el mensaje pasa
    /// de [`MAX_MENSAJE_NOISE`]. Tras cualquier error el apretón queda inservible.
    pub fn escribir(
        &mut self,
        carga: impl FnOnce(&[u8; 32]) -> Vec<u8>,
    ) -> Result<Vec<u8>, ErrorNoise> {
        let resultado = self
            .turno(true)
            .and_then(|indice| self.escribir_mensaje(indice, carga));
        self.cerrar_paso(resultado)
    }

    /// Lee el siguiente mensaje que toca recibir. Devuelve la carga y el `h` previo a descifrarla.
    ///
    /// # Errors
    /// [`ErrorNoise::FueraDeTurno`] si no toca leer; [`ErrorNoise::MensajeLargo`],
    /// [`ErrorNoise::MensajeCorto`], [`ErrorNoise::Etiqueta`] o [`ErrorNoise::SecretoNulo`] si el
    /// mensaje no vale. Tras cualquier error el apretón queda inservible.
    pub fn leer(&mut self, mensaje: &[u8]) -> Result<LeidoDelApreton, ErrorNoise> {
        let resultado = self
            .turno(false)
            .and_then(|indice| self.leer_mensaje(indice, mensaje));
        self.cerrar_paso(resultado)
    }

    /// Tras el tercer mensaje: el canal de transporte y el `h` final. El iniciador envía con `k1`
    /// y recibe con `k2`; el respondedor, al revés.
    ///
    /// # Errors
    /// [`ErrorNoise::FueraDeTurno`] si faltan mensajes o el apretón falló.
    pub fn terminar(self) -> Result<(CanalNoise, [u8; 32]), ErrorNoise> {
        if self.fase != Fase::Hecho {
            return Err(ErrorNoise::FueraDeTurno);
        }
        let hash = *self.simetrico.hash();
        let (k1, k2) = self.simetrico.dividir()?;
        let canal = match self.rol {
            RolNoise::Iniciador => CanalNoise::nuevo(k1, k2),
            RolNoise::Respondedor => CanalNoise::nuevo(k2, k1),
        };
        Ok((canal, hash))
    }

    /// El `h` vigente (pruebas internas: el `h` tras el mensaje 1 no lo ve nadie más).
    #[cfg(test)]
    pub(super) fn hash_vigente(&self) -> [u8; 32] {
        *self.simetrico.hash()
    }

    /// Índice del mensaje que toca si a este rol le toca escribir (`escribe`) o leer.
    fn turno(&self, escribe: bool) -> Result<usize, ErrorNoise> {
        let Fase::Mensaje(indice) = self.fase else {
            return Err(ErrorNoise::FueraDeTurno);
        };
        let me_toca_escribir = (indice % 2 == 0) == (self.rol == RolNoise::Iniciador);
        if me_toca_escribir == escribe {
            Ok(indice)
        } else {
            Err(ErrorNoise::FueraDeTurno)
        }
    }

    /// Avanza de fase si el paso salió bien; si no, deja el apretón roto (fail-closed: un estado
    /// a medio mezclar no debe volver a usarse).
    fn cerrar_paso<T>(&mut self, resultado: Result<T, ErrorNoise>) -> Result<T, ErrorNoise> {
        self.fase = match (&resultado, self.fase) {
            (Ok(_), Fase::Mensaje(indice)) if indice + 1 < PATRON.len() => {
                Fase::Mensaje(indice + 1)
            }
            (Ok(_), Fase::Mensaje(_)) => Fase::Hecho,
            _ => Fase::Roto,
        };
        resultado
    }

    fn escribir_mensaje(
        &mut self,
        indice: usize,
        carga: impl FnOnce(&[u8; 32]) -> Vec<u8>,
    ) -> Result<Vec<u8>, ErrorNoise> {
        let mut mensaje = Vec::new();
        for ficha in fichas(indice)? {
            match *ficha {
                Ficha::E => {
                    let publica = self.efimera.publica();
                    mensaje.extend_from_slice(publica.bytes());
                    self.simetrico.mezclar_hash(publica.bytes());
                }
                Ficha::S => {
                    let publica = self.estatica.publica();
                    mensaje.extend(self.simetrico.cifrar_y_hash(publica.bytes())?);
                }
                Ficha::Acuerdo(iniciador, respondedor) => self.acordar(iniciador, respondedor)?,
            }
        }
        let texto = carga(self.simetrico.hash());
        mensaje.extend(self.simetrico.cifrar_y_hash(&texto)?);
        if mensaje.len() > MAX_MENSAJE_NOISE {
            return Err(ErrorNoise::MensajeLargo);
        }
        Ok(mensaje)
    }

    fn leer_mensaje(
        &mut self,
        indice: usize,
        mensaje: &[u8],
    ) -> Result<LeidoDelApreton, ErrorNoise> {
        if mensaje.len() > MAX_MENSAJE_NOISE {
            return Err(ErrorNoise::MensajeLargo);
        }
        let mut resto = mensaje;
        for ficha in fichas(indice)? {
            match *ficha {
                Ficha::E => {
                    let publica = tomar_clave(&mut resto)?;
                    self.simetrico.mezclar_hash(&publica);
                    self.remota_efimera = Some(ClavePublicaX25519::desde_bytes(publica));
                }
                Ficha::S => {
                    // Con clave, la estática viaja cifrada: 32 bytes más la etiqueta.
                    let longitud = if self.simetrico.tiene_clave() { 48 } else { 32 };
                    let cifrada = tomar(&mut resto, longitud)?;
                    let publica: [u8; 32] = self
                        .simetrico
                        .descifrar_y_hash(cifrada)?
                        .try_into()
                        .map_err(|_| ErrorNoise::MensajeCorto)?;
                    self.remota_estatica = Some(ClavePublicaX25519::desde_bytes(publica));
                }
                Ficha::Acuerdo(iniciador, respondedor) => self.acordar(iniciador, respondedor)?,
            }
        }
        let hash_previo = *self.simetrico.hash();
        let carga = self.simetrico.descifrar_y_hash(resto)?;
        Ok(LeidoDelApreton { carga, hash_previo })
    }

    /// `MixKey(DH(local, remota))` de una ficha de dos letras: cada lado toma como local la letra
    /// de su rol y como remota la del otro.
    fn acordar(&mut self, iniciador: Clave, respondedor: Clave) -> Result<(), ErrorNoise> {
        let (local, remota) = match self.rol {
            RolNoise::Iniciador => (iniciador, respondedor),
            RolNoise::Respondedor => (respondedor, iniciador),
        };
        let privada = match local {
            Clave::Efimera => &self.efimera,
            Clave::Estatica => &self.estatica,
        };
        // El patrón fijo garantiza que la clave remota ya llegó; si faltara sería un patrón mal
        // escrito, y el apretón se rompe en vez de seguir.
        let publica = match remota {
            Clave::Efimera => self.remota_efimera,
            Clave::Estatica => self.remota_estatica,
        }
        .ok_or(ErrorNoise::FueraDeTurno)?;
        let secreto = privada.acordar(&publica)?;
        self.simetrico.mezclar_clave(secreto.exponer())
    }
}

/// Las fichas del mensaje `indice` (fuera de rango es fuera de turno).
fn fichas(indice: usize) -> Result<&'static [Ficha], ErrorNoise> {
    PATRON.get(indice).copied().ok_or(ErrorNoise::FueraDeTurno)
}

/// Separa los `n` primeros bytes de `resto`.
fn tomar<'a>(resto: &mut &'a [u8], n: usize) -> Result<&'a [u8], ErrorNoise> {
    if resto.len() < n {
        return Err(ErrorNoise::MensajeCorto);
    }
    let (cabeza, cola) = resto.split_at(n);
    *resto = cola;
    Ok(cabeza)
}

/// Separa una clave pública en claro (32 bytes).
fn tomar_clave(resto: &mut &[u8]) -> Result<[u8; 32], ErrorNoise> {
    tomar(resto, 32)?
        .try_into()
        .map_err(|_| ErrorNoise::MensajeCorto)
}
