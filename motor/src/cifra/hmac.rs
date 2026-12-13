//! HMAC-SHA-256 (RFC 2104 / RFC 4231).
//!
//! Puerta pública: [`hmac_sha256`].

use super::secreto::Secreto;
use super::sha256::{sha256, Sha256};

const BLOQUE: usize = 64;

/// HMAC-SHA-256 de `mensaje` con `clave` (de cualquier longitud).
///
/// Una clave mayor que el bloque (64 bytes) se sustituye por su SHA-256, como
/// manda la norma; una menor se rellena con ceros.
pub fn hmac_sha256(clave: &[u8], mensaje: &[u8]) -> [u8; 32] {
    // La clave y sus dos derivadas XOR viven en `Secreto` (se borran al soltarse) y no en `Vec`
    // ni en arreglos sueltos: la clave del relé y la de firma pasan por aquí y no deben quedar en
    // memoria liberada.
    let mut k = Secreto::<BLOQUE>::nuevo([0u8; BLOQUE]);
    if clave.len() > BLOQUE {
        k.exponer_mut()[..32].copy_from_slice(&sha256(clave));
    } else {
        k.exponer_mut()[..clave.len()].copy_from_slice(clave);
    }
    let mut interior_clave = Secreto::<BLOQUE>::nuevo([0x36; BLOQUE]);
    let mut exterior_clave = Secreto::<BLOQUE>::nuevo([0x5c; BLOQUE]);
    for ((i, e), b) in interior_clave
        .exponer_mut()
        .iter_mut()
        .zip(exterior_clave.exponer_mut().iter_mut())
        .zip(k.exponer())
    {
        *i ^= b;
        *e ^= b;
    }

    let mut interior = Sha256::new();
    interior.actualizar(interior_clave.exponer());
    interior.actualizar(mensaje);
    let resumen_interior = interior.finalizar();

    let mut exterior = Sha256::new();
    exterior.actualizar(exterior_clave.exponer());
    exterior.actualizar(&resumen_interior);
    exterior.finalizar()
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::cifra::{hex_codificar, hex_decodificar};

    fn caso(clave_hex: &str, datos: &[u8], esperado: &str) {
        let clave = hex_decodificar(clave_hex).unwrap();
        assert_eq!(hex_codificar(&hmac_sha256(&clave, datos)), esperado);
    }

    // Casos de prueba 1-4, 6 y 7 de RFC 4231 (el 5 es de salida truncada).
    #[test]
    fn vectores_rfc_4231() {
        caso(
            "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b",
            b"Hi There",
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
        );
        caso(
            "4a656665",
            b"what do ya want for nothing?",
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
        );
        caso(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            &[0xdd; 50],
            "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe",
        );
        caso(
            "0102030405060708090a0b0c0d0e0f10111213141516171819",
            &[0xcd; 50],
            "82558a389a443c0ea4cc819899f2083a85f0faa3e578f8077a2e3ff46729665b",
        );
        // Claves de 131 bytes (mayores que el bloque).
        let larga = "aa".repeat(131);
        caso(
            &larga,
            b"Test Using Larger Than Block-Size Key - Hash Key First",
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54",
        );
        caso(
            &larga,
            b"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.",
            "9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2",
        );
    }
}
