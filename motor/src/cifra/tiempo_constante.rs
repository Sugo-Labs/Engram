//! Piezas de tiempo constante: comparar sin cortocircuito y elegir entre dos valores sin ramas.
//!
//! Un único dueño para la regla «nada que dependa de un secreto decide una rama ni un índice»: el
//! campo de la curva, los escalares y Poly1305 eligen con estas máscaras, y las etiquetas y firmas
//! se comparan con [`comparar_tiempo_constante`].
//!
//! Puerta pública: [`comparar_tiempo_constante`]. Interna al módulo `cifra`: [`mascara`].

/// Compara dos secuencias de bytes sin cortocircuitar en el primer byte distinto.
///
/// Por qué: comparar firmas o tokens con `==` filtra por tiempo cuántos bytes
/// iniciales coinciden. Aquí el tiempo solo depende de la longitud, que no es
/// secreta (las longitudes distintas devuelven `false` de inmediato).
pub fn comparar_tiempo_constante(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let diferencia = a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y));
    // `black_box` impide que el optimizador convierta el acumulado en una salida temprana.
    std::hint::black_box(diferencia) == 0
}

/// Máscara de 64 bits a partir de un bit (0 o 1): `0` para 0 y todo unos para 1.
///
/// `black_box` oculta al optimizador que el valor solo puede ser 0 o 1; sin eso podría convertir
/// la selección `(a & m) | (b & !m)` en un salto condicional que depende del secreto.
pub(crate) fn mascara(bit: u64) -> u64 {
    0u64.wrapping_sub(std::hint::black_box(bit & 1))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn comparacion() {
        assert!(comparar_tiempo_constante(b"", b""));
        assert!(comparar_tiempo_constante(b"abc", b"abc"));
        assert!(!comparar_tiempo_constante(b"abc", b"abd"));
        assert!(!comparar_tiempo_constante(b"abc", b"ab"));
        assert!(!comparar_tiempo_constante(b"\x00", b"\x01"));
    }

    #[test]
    fn mascaras() {
        assert_eq!(mascara(0), 0);
        assert_eq!(mascara(1), u64::MAX);
        // Solo cuenta el bit bajo.
        assert_eq!(mascara(2), 0);
    }
}
