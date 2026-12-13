//! Curve25519: el cuerpo GF(2^255 - 19), los puntos de Edwards de Ed25519 y los escalares módulo
//! L. Un único cuerpo para Ed25519 ([`super::ed25519`]) y X25519 ([`super::x25519`]).
//!
//! Interno a `cifra`: nadie fuera opera con elementos, puntos o escalares; la puerta pública son
//! las claves y firmas de Ed25519 y X25519.

pub(crate) mod campo;
pub(crate) mod escalar;
pub(crate) mod punto;
