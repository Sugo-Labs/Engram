//! Autenticador Poly1305 (RFC 8439 §2.5) con clave de un solo uso.
//!
//! Aritmética módulo 2^130 - 5 en cinco miembros de 26 bits (esquema de poly1305-donna): productos
//! en `u64` sin desbordar, reducción y elección final con máscara, sin ramas ni índices que
//! dependan de la clave ni del mensaje.
//!
//! Puerta (interna a `cifra`): [`poly1305`].

use crate::cifra::tiempo_constante::mascara;

const M26: u32 = (1 << 26) - 1;

fn le32(b: &[u8]) -> u32 {
    let mut cuatro = [0u8; 4];
    cuatro.copy_from_slice(&b[..4]);
    u32::from_le_bytes(cuatro)
}

/// Etiqueta de 16 bytes de `mensaje` con la clave de un solo uso `clave` = r || s.
pub(crate) fn poly1305(clave: &[u8; 32], mensaje: &[u8]) -> [u8; 16] {
    // r con el recorte de RFC 8439 §2.5.1, ya repartido en miembros de 26 bits.
    let r = [
        le32(&clave[0..]) & 0x03ff_ffff,
        (le32(&clave[3..]) >> 2) & 0x03ff_ff03,
        (le32(&clave[6..]) >> 4) & 0x03ff_c0ff,
        (le32(&clave[9..]) >> 6) & 0x03f0_3fff,
        (le32(&clave[12..]) >> 8) & 0x000f_ffff,
    ]
    .map(u64::from);
    // 2^130 = 5 (mod p): los productos que pasan de 2^130 vuelven multiplicados por 5.
    let s5 = [r[1] * 5, r[2] * 5, r[3] * 5, r[4] * 5];
    let mut h = [0u32; 5];

    for trozo in mensaje.chunks(16) {
        // Bloque con el 1 de cierre: en un bloque completo es el bit 128; en el último incompleto
        // va justo detrás de los datos y el bit 128 queda a 0.
        let mut b = [0u8; 17];
        b[..trozo.len()].copy_from_slice(trozo);
        b[trozo.len()] = 1;
        h[0] += le32(&b[0..]) & M26;
        h[1] += (le32(&b[3..]) >> 2) & M26;
        h[2] += (le32(&b[6..]) >> 4) & M26;
        h[3] += (le32(&b[9..]) >> 6) & M26;
        h[4] += (le32(&b[12..]) >> 8) | (u32::from(b[16]) << 24);

        let h64 = h.map(u64::from);
        let d0 = h64[0] * r[0] + h64[1] * s5[3] + h64[2] * s5[2] + h64[3] * s5[1] + h64[4] * s5[0];
        let d1 = h64[0] * r[1] + h64[1] * r[0] + h64[2] * s5[3] + h64[3] * s5[2] + h64[4] * s5[1];
        let d2 = h64[0] * r[2] + h64[1] * r[1] + h64[2] * r[0] + h64[3] * s5[3] + h64[4] * s5[2];
        let d3 = h64[0] * r[3] + h64[1] * r[2] + h64[2] * r[1] + h64[3] * r[0] + h64[4] * s5[3];
        let d4 = h64[0] * r[4] + h64[1] * r[3] + h64[2] * r[2] + h64[3] * r[1] + h64[4] * r[0];

        let mut c = d0 >> 26;
        h[0] = (d0 as u32) & M26;
        let d1 = d1 + c;
        c = d1 >> 26;
        h[1] = (d1 as u32) & M26;
        let d2 = d2 + c;
        c = d2 >> 26;
        h[2] = (d2 as u32) & M26;
        let d3 = d3 + c;
        c = d3 >> 26;
        h[3] = (d3 as u32) & M26;
        let d4 = d4 + c;
        c = d4 >> 26;
        h[4] = (d4 as u32) & M26;
        h[0] += (c as u32) * 5;
        let c = h[0] >> 26;
        h[0] &= M26;
        h[1] += c;
    }

    // Acarreo completo.
    let mut c = h[1] >> 26;
    h[1] &= M26;
    h[2] += c;
    c = h[2] >> 26;
    h[2] &= M26;
    h[3] += c;
    c = h[3] >> 26;
    h[3] &= M26;
    h[4] += c;
    c = h[4] >> 26;
    h[4] &= M26;
    h[0] += c * 5;
    c = h[0] >> 26;
    h[0] &= M26;
    h[1] += c;

    // g = h + 5 - 2^130; si no es negativo, h >= p y el resultado es g. Elección con máscara.
    let mut g = [0u32; 5];
    g[0] = h[0] + 5;
    c = g[0] >> 26;
    g[0] &= M26;
    g[1] = h[1] + c;
    c = g[1] >> 26;
    g[1] &= M26;
    g[2] = h[2] + c;
    c = g[2] >> 26;
    g[2] &= M26;
    g[3] = h[3] + c;
    c = g[3] >> 26;
    g[3] &= M26;
    g[4] = (h[4] + c).wrapping_sub(1 << 26);
    // Bit alto de g[4] a 1: g negativo, se queda h.
    let usar_g = mascara(u64::from((g[4] >> 31) ^ 1)) as u32;
    for (x, y) in h.iter_mut().zip(g) {
        *x = (*x & !usar_g) | (y & usar_g);
    }

    // h a 128 bits y suma de s módulo 2^128.
    let h0 = u64::from(h[0] | (h[1] << 26));
    let h1 = u64::from((h[1] >> 6) | (h[2] << 20));
    let h2 = u64::from((h[2] >> 12) | (h[3] << 14));
    let h3 = u64::from((h[3] >> 18) | (h[4] << 8));
    let mut salida = [0u8; 16];
    let mut acarreo = 0u64;
    for (i, (hi, d)) in [h0, h1, h2, h3]
        .into_iter()
        .zip(salida.as_chunks_mut::<4>().0)
        .enumerate()
    {
        let f = hi + u64::from(le32(&clave[16 + 4 * i..])) + acarreo;
        *d = (f as u32).to_le_bytes();
        acarreo = f >> 32;
    }
    salida
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::cifra::vectores_rfc8439::POLY1305;
    use crate::cifra::{hex_codificar, hex_decodificar};

    // RFC 8439 §2.5.2 (el ejemplo) y apéndice A.3 (los once vectores, con los bordes de la
    // reducción parcial y del desbordamiento de s).
    #[test]
    fn vectores_rfc_8439() {
        let clave: [u8; 32] =
            hex_decodificar("85d6be7857556d337f4452fe42d506a80103808afb0db2fd4abff6af4149f51b")
                .unwrap()
                .try_into()
                .unwrap();
        assert_eq!(
            hex_codificar(&poly1305(&clave, b"Cryptographic Forum Research Group")),
            "a8061dc1305136c6c22b8baf0c0127a9"
        );
        for (i, (k, m, t)) in POLY1305.iter().enumerate() {
            let k: [u8; 32] = hex_decodificar(k).unwrap().try_into().unwrap();
            assert_eq!(
                hex_codificar(&poly1305(&k, &hex_decodificar(m).unwrap())),
                *t,
                "A.3 #{}",
                i + 1
            );
        }
    }
}
