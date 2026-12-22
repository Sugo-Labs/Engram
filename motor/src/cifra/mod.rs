//! Cifra propia: SHA-256, SHA-512, SHA-1 (claves de sesión y apretón WebSocket), HMAC-SHA-256,
//! firmas Ed25519 y acuerdo X25519 (sobre el mismo cuerpo de Curve25519), HKDF-SHA-256,
//! ChaCha20-Poly1305, claves Ed25519 en SPKI/PKCS#8 (DER y PEM), JWT EdDSA con su JWKS, el
//! apretón `Noise_XX_25519_ChaChaPoly_SHA256` con su canal,
//! hexadecimal, base64,
//! comparación en tiempo constante y bytes aleatorios del sistema operativo.
//!
//! Por qué es propio (decisión del dueño): hace de sustituto de `node:crypto` en
//! lo poco que Engram usa (firmas del canal local, tokens, huellas) sin arrastrar
//! una librería criptográfica entera ni una dependencia de terceros. Cada pieza es
//! pequeña y se valida contra los vectores oficiales (NIST, RFC 4231) y contra
//! `node:crypto` en las pruebas diferenciales.
//!
//! Puerta pública: [`sha256`], [`Sha256`], [`sha512`], [`Sha512`], [`sha1`], [`hmac_sha256`],
//! [`ClavePrivadaEd25519`], [`ClavePublicaEd25519`], [`FirmaEd25519`], [`ClavePrivadaX25519`],
//! [`ClavePublicaX25519`], [`SecretoCompartido`], [`hkdf_sha256`], [`ClaveChaCha20Poly1305`],
//! [`MaterialPrivado`] (con las claves Ed25519 en DER y PEM), [`Jwks`], [`verificar_jwt`],
//! [`leer_reclamaciones_sin_verificar`], [`LIMITE_JWT`], [`Algoritmo`], el núcleo Noise XX
//! ([`ApretonXX`], [`LeidoDelApreton`], [`CanalNoise`], [`RolNoise`], [`NOMBRE_NOISE_XX`],
//! [`MAX_MENSAJE_NOISE`]),
//! [`hex_codificar`], [`hex_decodificar`], [`base64_codificar`], [`base64_decodificar`],
//! [`base64url_codificar`], [`base64url_decodificar`], [`comparar_tiempo_constante`],
//! [`bytes_aleatorios`], [`uuid_v4`], [`Huella`] (SHA-256 como tipo, con su texto canónico).

mod aleatorio;
mod algoritmo;
mod base64;
mod chacha20;
mod chacha20poly1305;
mod claves;
mod curva25519;
mod ed25519;
mod hex;
mod hkdf;
mod hmac;
mod huella;
mod jwt;
mod noise;
mod poly1305;
mod secreto;
mod sha1;
mod sha256;
mod sha512;
mod tiempo_constante;
#[cfg(test)]
mod vectores_rfc8439;
mod x25519;

pub use aleatorio::{bytes_aleatorios, uuid_v4, uuid_v4_desde_bytes};
// Interno del crate: el azar en un arreglo fijo lo usan las claves de aquí y los accesos del panel.
pub(crate) use aleatorio::bytes_aleatorios_fijos;
pub use algoritmo::Algoritmo;
pub use base64::{
    base64_codificar, base64_decodificar, base64url_codificar, base64url_decodificar,
};
pub use chacha20poly1305::ClaveChaCha20Poly1305;
pub use ed25519::{ClavePrivadaEd25519, ClavePublicaEd25519, FirmaEd25519};
pub use hex::{hex_codificar, hex_decodificar};
// Interno del crate: la lectura hexadecimal canónica la comparten la huella y el fichero de firma
// del actualizador.
pub(crate) use hex::{hex_canonico_en, ErrorHexCanonico};
pub use hkdf::hkdf_sha256;
pub use hmac::hmac_sha256;
pub use huella::{ErrorHuella, Huella};
pub use jwt::{leer_reclamaciones_sin_verificar, verificar_jwt, Jwks, LIMITE_JWT};
pub use noise::{
    ApretonXX, CanalNoise, LeidoDelApreton, RolNoise, MAX_MENSAJE_NOISE, NOMBRE_NOISE_XX,
};
pub use secreto::MaterialPrivado;
// Interno del crate: el secreto de la pregunta del relé (`colmena::rele::suite`) guarda sus
// bytes aquí para no reimplementar el borrado, que tiene un solo dueño.
pub(crate) use secreto::Secreto;
pub use sha1::sha1;
pub use sha256::{sha256, Sha256};
pub use sha512::{sha512, Sha512};
pub use tiempo_constante::comparar_tiempo_constante;
pub use x25519::{ClavePrivadaX25519, ClavePublicaX25519, SecretoCompartido};
