//! SHA-1 (RFC 3174), solo de una llamada.
//!
//! Por qué existe a pesar de estar roto como función de seguridad: la clave de una sesión es
//! `sha1(client_id · ide_session_id)` desde que Engram guarda sesiones (`Sessions.sessionKey`,
//! `Sessions.js:36`) y vive en la columna `session_key UNIQUE` de las bases ya creadas. Cambiar
//! de función partiría cada sesión en curso en dos filas (el defecto que `repair` ya limpia).
//! El otro uso es el que fija el RFC 6455 para el apretón WebSocket (`Sec-WebSocket-Accept`), que
//! solo prueba que el servidor entiende el protocolo. NO se usa para firmar ni autenticar nada:
//! para eso está `sha256`.
//!
//! Puerta pública: [`sha1`].

/// SHA-1 de un mensaje completo (20 bytes).
pub fn sha1(datos: &[u8]) -> [u8; 20] {
    let mut estado: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    // Relleno: un 1, ceros hasta dejar 8 bytes libres y la longitud en bits (big endian).
    let bits = (datos.len() as u64).wrapping_mul(8);
    let mut mensaje = datos.to_vec();
    mensaje.push(0x80);
    while mensaje.len() % 64 != 56 {
        mensaje.push(0);
    }
    mensaje.extend_from_slice(&bits.to_be_bytes());
    for bloque in mensaje.as_chunks::<64>().0 {
        comprimir(&mut estado, bloque);
    }
    let mut salida = [0u8; 20];
    for (i, palabra) in estado.iter().enumerate() {
        salida[i * 4..i * 4 + 4].copy_from_slice(&palabra.to_be_bytes());
    }
    salida
}

fn comprimir(estado: &mut [u32; 5], bloque: &[u8; 64]) {
    let mut w = [0u32; 80];
    for (i, palabra) in bloque.as_chunks::<4>().0.iter().enumerate() {
        w[i] = u32::from_be_bytes(*palabra);
    }
    for i in 16..80 {
        w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
    }
    let [mut a, mut b, mut c, mut d, mut e] = *estado;
    for (i, palabra) in w.iter().enumerate() {
        let (f, k) = match i {
            0..=19 => ((b & c) | (!b & d), 0x5A82_7999),
            20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
            40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
            _ => (b ^ c ^ d, 0xCA62_C1D6),
        };
        let t = a
            .rotate_left(5)
            .wrapping_add(f)
            .wrapping_add(e)
            .wrapping_add(k)
            .wrapping_add(*palabra);
        e = d;
        d = c;
        c = b.rotate_left(30);
        b = a;
        a = t;
    }
    for (s, v) in estado.iter_mut().zip([a, b, c, d, e]) {
        *s = s.wrapping_add(v);
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::cifra::hex_codificar;

    #[test]
    fn vectores_del_rfc_3174() {
        assert_eq!(
            hex_codificar(&sha1(b"abc")),
            "a9993e364706816aba3e25717850c26c9cd0d89d"
        );
        assert_eq!(
            hex_codificar(&sha1(b"")),
            "da39a3ee5e6b4b0d3255bfef95601890afd80709"
        );
        assert_eq!(
            hex_codificar(&sha1(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
    }

    #[test]
    fn el_relleno_cruza_el_limite_de_bloque() {
        // 55, 56 y 64 bytes son las longitudes donde el relleno cambia de bloque.
        assert_eq!(
            hex_codificar(&sha1(&[b'a'; 55])),
            "c1c8bbdc22796e28c0e15163d20899b65621d65a"
        );
        assert_eq!(
            hex_codificar(&sha1(&[b'a'; 56])),
            "c2db330f6083854c99d4b5bfb6e8f29f201be699"
        );
        assert_eq!(
            hex_codificar(&sha1(&[b'a'; 64])),
            "0098ba824b5c16427bd7a1122a5a442a25ec644d"
        );
    }
}
