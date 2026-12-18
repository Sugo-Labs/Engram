//! CRC-32 del formato zip (polinomio reflejado `0xEDB88320`, valor inicial y final `0xFFFFFFFF`):
//! con él se comprueba que lo descomprimido de una VSIX es lo que el empaquetador guardó.
//!
//! Bit a bit y sin tabla, a propósito: solo se calcula sobre un `package.json` (acotado por
//! [`super::MAX_PACKAGE_JSON`]), así que la tabla no compensa y sin ella no hay ningún índice.
//!
//! Puerta pública: [`crc32`].

/// Polinomio del CRC-32 de zip, en su forma reflejada.
const POLINOMIO: u32 = 0xEDB8_8320;

/// CRC-32 de `datos`, el mismo que guarda el directorio central de un zip.
pub fn crc32(datos: &[u8]) -> u32 {
    !datos.iter().fold(!0u32, |c, &b| {
        (0..8).fold(c ^ u32::from(b), |c, _| {
            if c & 1 == 1 {
                POLINOMIO ^ (c >> 1)
            } else {
                c >> 1
            }
        })
    })
}

#[cfg(test)]
mod pruebas {
    use super::crc32;

    /// Valores de referencia del CRC-32 de zip (el «check» del catálogo de CRC).
    #[test]
    fn valores_de_referencia() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(
            crc32(b"The quick brown fox jumps over the lazy dog"),
            0x414F_A339
        );
    }
}
