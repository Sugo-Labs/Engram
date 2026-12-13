//! Núcleo Noise genérico: `Noise_XX_25519_ChaChaPoly_SHA256` (especificación de Noise, revisión
//! 34), sin nada de quien lo use (ni carnets, ni firmas, ni JSON, ni base64).
//!
//! Por qué XX: no necesita conocer de antemano la clave estática del otro extremo, autentica a los
//! dos y cifra las dos identidades. Las claves (estática y efímera) se inyectan: en producción las
//! genera el llamador con [`super::ClavePrivadaX25519::generar`]; en las pruebas son fijas, y así
//! los vectores públicos y el oráculo de Node reproducen cada byte.
//!
//! Troceo por responsabilidad (cada pieza, un dueño):
//! - `simetrico`: estado de cifrado (clave y contador de nonces) y estado simétrico (`ck`, `h`),
//!   con `MezclarHash`, `MezclarClave`, `CifrarYHash`, `DescifrarYHash` y `Dividir`.
//! - `apreton`: las fichas del patrón XX y el turno de cada rol ([`ApretonXX`]).
//! - `canal`: el transporte tras el apretón ([`CanalNoise`]).
//!
//! `ck`, las claves de cifrado y `k1`/`k2` viven en `Secreto` (se borran al soltarse) y nada de
//! eso aparece en `Debug` ni en los errores.
//!
//! Puerta pública: [`RolNoise`], [`ApretonXX`], [`LeidoDelApreton`], [`CanalNoise`],
//! [`NOMBRE_NOISE_XX`], [`MAX_MENSAJE_NOISE`].

mod apreton;
mod canal;
mod simetrico;

#[cfg(test)]
mod pruebas;

pub use apreton::{ApretonXX, LeidoDelApreton, RolNoise};
pub use canal::CanalNoise;

/// Nombre del protocolo. Mide justo 32 bytes (HASHLEN de SHA-256), así que el `h` inicial es el
/// nombre tal cual, sin relleno ni resumen.
pub const NOMBRE_NOISE_XX: &[u8; 32] = b"Noise_XX_25519_ChaChaPoly_SHA256";

/// Tope de un mensaje Noise, de apretón o de transporte, etiquetas incluidas (límite del marco de
/// la especificación).
pub const MAX_MENSAJE_NOISE: usize = 65535;
