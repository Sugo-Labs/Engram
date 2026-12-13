//! Cifrado de flujo ChaCha20 (RFC 8439 §2.3 y §2.4): clave de 256 bits, nonce de 96 y contador de
//! bloque de 32.
//!
//! Solo sumas, rotaciones y XOR de 32 bits: de tiempo constante por construcción, sin tablas.
//!
//! Puerta (interna a `cifra`): [`bloque`] y [`aplicar`].

/// «expand 32-byte k» en cuatro palabras little endian.
const CONSTANTES: [u32; 4] = [0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574];

fn cuarto_de_vuelta(e: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    e[a] = e[a].wrapping_add(e[b]);
    e[d] = (e[d] ^ e[a]).rotate_left(16);
    e[c] = e[c].wrapping_add(e[d]);
    e[b] = (e[b] ^ e[c]).rotate_left(12);
    e[a] = e[a].wrapping_add(e[b]);
    e[d] = (e[d] ^ e[a]).rotate_left(8);
    e[c] = e[c].wrapping_add(e[d]);
    e[b] = (e[b] ^ e[c]).rotate_left(7);
}

/// Un bloque de 64 bytes de flujo (RFC 8439 §2.3).
pub(crate) fn bloque(clave: &[u8; 32], contador: u32, nonce: &[u8; 12]) -> [u8; 64] {
    let mut inicial = [0u32; 16];
    inicial[..4].copy_from_slice(&CONSTANTES);
    for (d, o) in inicial[4..12].iter_mut().zip(clave.as_chunks::<4>().0) {
        *d = u32::from_le_bytes(*o);
    }
    inicial[12] = contador;
    for (d, o) in inicial[13..].iter_mut().zip(nonce.as_chunks::<4>().0) {
        *d = u32::from_le_bytes(*o);
    }
    let mut e = inicial;
    for _ in 0..10 {
        // Vuelta de columnas y vuelta de diagonales.
        cuarto_de_vuelta(&mut e, 0, 4, 8, 12);
        cuarto_de_vuelta(&mut e, 1, 5, 9, 13);
        cuarto_de_vuelta(&mut e, 2, 6, 10, 14);
        cuarto_de_vuelta(&mut e, 3, 7, 11, 15);
        cuarto_de_vuelta(&mut e, 0, 5, 10, 15);
        cuarto_de_vuelta(&mut e, 1, 6, 11, 12);
        cuarto_de_vuelta(&mut e, 2, 7, 8, 13);
        cuarto_de_vuelta(&mut e, 3, 4, 9, 14);
    }
    let mut salida = [0u8; 64];
    for ((d, x), y) in salida.as_chunks_mut::<4>().0.iter_mut().zip(e).zip(inicial) {
        *d = x.wrapping_add(y).to_le_bytes();
    }
    salida
}

/// Cifra o descifra `datos` en su sitio (XOR con el flujo) empezando en el bloque `contador`.
///
/// El llamador garantiza que el contador no da la vuelta: `datos` cabe en los bloques que quedan
/// hasta 2^32 (el AEAD lo comprueba antes de llamar). Si diera la vuelta se repetiría flujo.
pub(crate) fn aplicar(clave: &[u8; 32], contador: u32, nonce: &[u8; 12], datos: &mut [u8]) {
    for (i, trozo) in datos.chunks_mut(64).enumerate() {
        let flujo = bloque(clave, contador.wrapping_add(i as u32), nonce);
        for (d, f) in trozo.iter_mut().zip(flujo) {
            *d ^= f;
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::cifra::hex_decodificar;
    use crate::cifra::vectores_rfc8439::{BLOQUES, CIFRADOS};

    fn fijo<const N: usize>(h: &str) -> [u8; N] {
        hex_decodificar(h).unwrap().try_into().unwrap()
    }

    // RFC 8439 §2.3.2: el bloque de ejemplo.
    #[test]
    fn bloque_de_ejemplo_2_3_2() {
        let clave: [u8; 32] = core::array::from_fn(|i| i as u8);
        let nonce = fijo::<12>("000000090000004a00000000");
        assert_eq!(
            crate::cifra::hex_codificar(&bloque(&clave, 1, &nonce)),
            "10f1e7e4d13b5915500fdd1fa32071c4c7d1f4c733c068030422aa9ac3d46c4ed2826446079faa0914c2d705d98b02a2b5129cd1de164eb9cbd083e8a2503c4e"
        );
    }

    // RFC 8439 apéndice A.1 (bloques) y A.2 (cifrado).
    #[test]
    fn vectores_rfc_8439_a1_y_a2() {
        for (clave, nonce, contador, flujo) in BLOQUES {
            assert_eq!(
                bloque(&fijo(clave), contador, &fijo(nonce)).to_vec(),
                hex_decodificar(flujo).unwrap()
            );
        }
        for (clave, nonce, contador, texto, cifrado) in CIFRADOS {
            let mut datos = hex_decodificar(texto).unwrap();
            aplicar(&fijo(clave), contador, &fijo(nonce), &mut datos);
            assert_eq!(datos, hex_decodificar(cifrado).unwrap());
        }
    }
}
