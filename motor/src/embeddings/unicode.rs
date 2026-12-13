//! Clases Unicode que consulta el pre-tokenizador de Qwen: `\p{L}`, `\p{N}` y `\s`.
//!
//! DECISIÓN sobre la tabla de letras (y de números): se usa una tabla GENERADA y
//! VERSIONADA (`unicode_tablas`) cuya fuente es la propia
//! `unicode-data.cpp` de llama.cpp, y una prueba (`tests/unicode_fuente.rs`) la contrasta
//! con esa fuente punto de código a punto de código. Se descartó:
//! - `char::is_alphabetic` de `std`: incluye `Nl` y `Other_Alphabetic` (signos vocálicos
//!   índicos, letras en círculo), 10.456 puntos que llama.cpp NO trata como letra; con
//!   él el hindi o el tailandés se trocearían distinto que en llama.cpp.
//! - Calcularla con otra versión de la UCD (la primera tabla del prototipo salía de
//!   Python con Unicode 15.0): difería de llama.cpp en 622 puntos (CJK Ext. I). La
//!   paridad que importa es con llama.cpp, no con una versión de Unicode cualquiera.
//! - `char::is_numeric` para `\p{N}`: su versión de Unicode depende del compilador y
//!   difería en 93 puntos; la tabla de números se genera igual que la de letras.
//!
//! Los blancos sí usan `char::is_whitespace` (propiedad `White_Space`, estable desde
//! hace décadas): coincide con los 25 puntos de `unicode_set_whitespace` de llama.cpp,
//! y la misma prueba lo comprueba.

use super::unicode_tablas::{LETRAS, NUMEROS};

/// ¿Cae `c` dentro de algún rango de `tabla` (ordenada y disjunta)? Búsqueda binaria.
fn en_tabla(tabla: &[(u32, u32)], c: char) -> bool {
    let cp = c as u32;
    tabla
        .binary_search_by(|&(a, b)| {
            if cp < a {
                std::cmp::Ordering::Greater
            } else if cp > b {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}

/// `\p{L}` tal como lo entiende llama.cpp.
pub fn es_letra(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphabetic();
    }
    en_tabla(LETRAS, c)
}

/// `\p{N}` tal como lo entiende llama.cpp.
pub fn es_numero(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_digit();
    }
    en_tabla(NUMEROS, c)
}

/// `\s` tal como lo entiende llama.cpp (`White_Space`).
pub fn es_blanco(c: char) -> bool {
    c.is_whitespace()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn las_tablas_estan_ordenadas_y_son_disjuntas() {
        for tabla in [LETRAS, NUMEROS] {
            for par in tabla.windows(2) {
                assert!(par[0].0 <= par[0].1 && par[0].1 + 1 < par[1].0, "{par:?}");
            }
        }
    }

    #[test]
    fn letras_no_son_alphabetic() {
        assert!(es_letra('ñ') && es_letra('ʰ') && es_letra('日'));
        // Signo vocálico devanagari (Mc, Other_Alphabetic) y número romano (Nl): no son \p{L}.
        assert!(!es_letra('\u{093F}') && '\u{093F}'.is_alphabetic());
        assert!(!es_letra('Ⅻ') && !es_letra('Ⓐ'));
    }

    #[test]
    fn numeros_y_blancos() {
        assert!(es_numero('7') && es_numero('Ⅻ') && es_numero('²') && es_numero('٣'));
        assert!(!es_numero('a') && !es_numero('日'));
        assert!(es_blanco('\u{3000}') && es_blanco('\n') && !es_blanco('a'));
    }
}
