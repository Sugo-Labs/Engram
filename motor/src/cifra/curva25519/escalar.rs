//! Escalares módulo L, el orden del subgrupo primo de Ed25519
//! (L = 2^252 + 27742317777372353535851937790883648493).
//!
//! Reducción por desplazamiento y resta condicional, bit a bit: 512 vueltas fijas, cada una con
//! una resta cuyo resultado se adopta o no con una máscara. Más lenta que Barrett o Montgomery,
//! pero sin constantes derivadas que se puedan copiar mal y de tiempo constante por construcción
//! (el escalar secreto de la firma pasa por aquí). Un par de miles de operaciones por firma.
//!
//! Puerta (interna a `cifra`): [`reducir_512`], [`multiplicar_y_sumar`], [`es_canonico`],
//! [`orden_en_bytes`].

use crate::cifra::tiempo_constante::mascara;

/// L en palabras de 64 bits little endian.
const L: [u64; 4] = [
    0x5812631a5cf5d3ed,
    0x14def9dea2f79cd6,
    0,
    0x1000000000000000,
];

/// L en 32 bytes little endian: el escalar con el que se comprueba que un punto está en el
/// subgrupo primo ([L]P = neutro), como exige la verificación estricta de Ed25519.
pub(crate) fn orden_en_bytes() -> [u8; 32] {
    let mut b = [0u8; 32];
    for (d, p) in b.as_chunks_mut::<8>().0.iter_mut().zip(L) {
        *d = p.to_le_bytes();
    }
    b
}

/// Lee 32 bytes little endian como cuatro palabras.
fn palabras(b: &[u8; 32]) -> [u64; 4] {
    let mut p = [0u64; 4];
    for (d, o) in p.iter_mut().zip(b.as_chunks::<8>().0) {
        *d = u64::from_le_bytes(*o);
    }
    p
}

/// `a - b` en 256 bits y el préstamo final (1 si `a < b`), sin ramas.
fn restar(a: &[u64; 4], b: &[u64; 4]) -> ([u64; 4], u64) {
    let mut r = [0u64; 4];
    let mut prestamo = 0u64;
    for ((d, x), y) in r.iter_mut().zip(a).zip(b) {
        let (t, p1) = x.overflowing_sub(*y);
        let (t, p2) = t.overflowing_sub(prestamo);
        *d = t;
        prestamo = u64::from(p1) | u64::from(p2);
    }
    (r, prestamo)
}

/// Reduce un entero de 512 bits (palabras little endian) módulo L, en tiempo constante.
fn reducir(x: &[u64; 8]) -> [u8; 32] {
    // Invariante: r < L < 2^253, así que 2r + 1 < 2L cabe en 256 bits y una resta basta.
    let mut r = [0u64; 4];
    for i in (0..512).rev() {
        let bit = (x[i / 64] >> (i % 64)) & 1;
        r = [
            (r[0] << 1) | bit,
            (r[1] << 1) | (r[0] >> 63),
            (r[2] << 1) | (r[1] >> 63),
            (r[3] << 1) | (r[2] >> 63),
        ];
        let (t, prestamo) = restar(&r, &L);
        // Sin préstamo, r >= L: se adopta la resta.
        let m = mascara(prestamo ^ 1);
        for (d, v) in r.iter_mut().zip(t) {
            *d = (*d & !m) | (v & m);
        }
    }
    let mut salida = [0u8; 32];
    for (d, palabra) in salida.as_chunks_mut::<8>().0.iter_mut().zip(r) {
        *d = palabra.to_le_bytes();
    }
    salida
}

/// Un resumen de 64 bytes (SHA-512) leído little endian y reducido módulo L.
pub(crate) fn reducir_512(h: &[u8; 64]) -> [u8; 32] {
    let mut x = [0u64; 8];
    for (d, o) in x.iter_mut().zip(h.as_chunks::<8>().0) {
        *d = u64::from_le_bytes(*o);
    }
    reducir(&x)
}

/// (a * b + c) mod L con `a`, `b` y `c` de 256 bits cualesquiera, en tiempo constante. Es el
/// S = (r + k * s) de la firma (RFC 8032 §5.1.6, paso 5), donde `s` es el escalar secreto.
pub(crate) fn multiplicar_y_sumar(a: &[u8; 32], b: &[u8; 32], c: &[u8; 32]) -> [u8; 32] {
    let a = palabras(a);
    let b = palabras(b);
    let c = palabras(c);
    // Producto escolar de 256 x 256 = 512 bits con acarreo en `u128` (nunca desborda:
    // (2^64 - 1)^2 + 2 (2^64 - 1) < 2^128), y luego la suma de c.
    let mut x = [0u64; 8];
    for (i, ai) in a.iter().enumerate() {
        let mut acarreo = 0u128;
        for (j, bj) in b.iter().enumerate() {
            let t = u128::from(*ai) * u128::from(*bj) + u128::from(x[i + j]) + acarreo;
            x[i + j] = t as u64;
            acarreo = t >> 64;
        }
        x[i + 4] = acarreo as u64;
    }
    let mut acarreo = 0u128;
    for (i, d) in x.iter_mut().enumerate() {
        let t = u128::from(*d) + u128::from(c.get(i).copied().unwrap_or(0)) + acarreo;
        *d = t as u64;
        acarreo = t >> 64;
    }
    // a, b < 2^256 y c < 2^256 dan menos de 2^512 + 2^256: en la firma a < L y b < 2^255, así que
    // el acarreo final es 0. En general se descarta (los llamadores respetan esas cotas).
    reducir(&x)
}

/// ¿Es `s` < L? La comprobación de RFC 8032 §5.1.7 (y de OpenSSL) que hace la firma no maleable.
/// Sobre datos públicos (la S de una firma recibida).
pub(crate) fn es_canonico(s: &[u8; 32]) -> bool {
    let (_, prestamo) = restar(&palabras(s), &L);
    prestamo == 1
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn canonicidad() {
        let l = orden_en_bytes();
        assert!(!es_canonico(&l));
        let mut l_menos_1 = l;
        l_menos_1[0] -= 1;
        assert!(es_canonico(&l_menos_1));
        assert!(es_canonico(&[0; 32]));
        assert!(!es_canonico(&[0xff; 32]));
    }

    #[test]
    fn reduccion() {
        // L reduce a 0; L + 5 a 5; 2^512 - 1 a su valor conocido (calculado con BigInt de Node).
        let mut h = [0u8; 64];
        h[..32].copy_from_slice(&orden_en_bytes());
        assert_eq!(reducir_512(&h), [0u8; 32]);
        h[0] += 5;
        let mut cinco = [0u8; 32];
        cinco[0] = 5;
        assert_eq!(reducir_512(&h), cinco);
        assert_eq!(
            crate::cifra::hex_codificar(&reducir_512(&[0xff; 64])),
            "000f9c44e31106a447938568a71b0ed065bef517d273ecce3d9a307c1b419903"
        );
        // (L - 1) * (L - 1) + 0 = 1 (mod L).
        let mut l_menos_1 = orden_en_bytes();
        l_menos_1[0] -= 1;
        let mut uno = [0u8; 32];
        uno[0] = 1;
        assert_eq!(multiplicar_y_sumar(&l_menos_1, &l_menos_1, &[0; 32]), uno);
        // 2 * 3 + 4 = 10.
        let n = |v: u8| {
            let mut b = [0u8; 32];
            b[0] = v;
            b
        };
        assert_eq!(multiplicar_y_sumar(&n(2), &n(3), &n(4)), n(10));
    }
}
