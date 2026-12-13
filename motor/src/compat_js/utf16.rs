//! Longitud y cortes de texto en unidades UTF-16, como `String.length` y `slice` de JavaScript.
//!
//! Por qué unidades UTF-16 y no bytes ni caracteres: el extracto de la sonda de lección y
//! la longitud de los bloques de un transcript se miden en Node con `length`/`slice`, y un
//! emoji cuenta 2. Medir de otro modo movería el corte o la cifra mostrada.
//!
//! DECISIÓN D-6: se cuenta como JavaScript, pero JAMÁS se parte una pareja de sustitutos.
//! Node puede cortar entre las dos mitades de un emoji y dejar un sustituto suelto, que
//! `JSON.stringify` escribe como `\ud83d`; un `String` de Rust no puede contenerlo. Cuando
//! un límite cae en medio de una pareja, aquí se corta UNA UNIDAD ANTES: el límite retrocede
//! al inicio del carácter. En el límite final el emoji queda fuera; en el inicial, dentro.
//! Es la única divergencia de salida que acepta el traspaso en los cortes.
//!
//! Puerta pública: [`longitud_utf16`], [`utf16_hasta_byte`], [`rango_utf16`], [`cortar_utf16`].

use std::ops::Range;

/// `texto.length` de JavaScript: unidades UTF-16 (un carácter fuera del plano básico vale 2).
pub fn longitud_utf16(texto: &str) -> usize {
    texto.chars().map(char::len_utf16).sum()
}

/// Unidades UTF-16 que hay antes del desplazamiento `byte` (que debe ser un límite de
/// carácter): convierte el índice en bytes de una coincidencia de regex en el `index` de JS.
pub fn utf16_hasta_byte(texto: &str, byte: usize) -> usize {
    texto
        .get(..byte)
        .map_or_else(|| longitud_utf16(texto), longitud_utf16)
}

/// Desplazamiento en bytes de la unidad UTF-16 `unidades`, retrocediendo al inicio del
/// carácter si cae en medio de una pareja de sustitutos (D-6); `texto.len()` si se pasa.
fn byte_de_unidad(texto: &str, unidades: usize) -> usize {
    let mut pos = 0usize;
    for (byte, c) in texto.char_indices() {
        let siguiente = pos + c.len_utf16();
        if unidades < siguiente {
            return byte;
        }
        pos = siguiente;
    }
    texto.len()
}

/// Rango en bytes de `texto.slice(inicio, fin)` con unidades UTF-16 y la regla D-6.
///
/// Como `slice`, un `inicio` no menor que `fin` da el rango vacío. Los límites que pasan
/// del final se recortan al final.
pub fn rango_utf16(texto: &str, inicio: usize, fin: usize) -> Range<usize> {
    if inicio >= fin {
        return 0..0;
    }
    let a = byte_de_unidad(texto, inicio);
    let b = byte_de_unidad(texto, fin);
    a..b.max(a)
}

/// `texto.slice(inicio, fin)` en unidades UTF-16, sin partir parejas de sustitutos (D-6).
pub fn cortar_utf16(texto: &str, inicio: usize, fin: usize) -> &str {
    &texto[rango_utf16(texto, inicio, fin)]
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn longitudes() {
        assert_eq!(longitud_utf16(""), 0);
        assert_eq!(longitud_utf16("añ"), 2);
        assert_eq!(longitud_utf16("a😀"), 3);
        assert_eq!(longitud_utf16("\u{FFFF}\u{10000}"), 3);
    }

    #[test]
    fn indice_desde_bytes() {
        let t = "ñ😀x";
        assert_eq!(utf16_hasta_byte(t, 0), 0);
        assert_eq!(utf16_hasta_byte(t, 2), 1);
        assert_eq!(utf16_hasta_byte(t, 6), 3);
        assert_eq!(utf16_hasta_byte(t, t.len()), 4);
    }

    #[test]
    fn cortes_sin_partir_parejas() {
        let t = "ab😀cd";
        // Límites limpios: igual que JavaScript.
        assert_eq!(cortar_utf16(t, 0, 2), "ab");
        assert_eq!(cortar_utf16(t, 2, 4), "😀");
        assert_eq!(cortar_utf16(t, 4, 99), "cd");
        // D-6: el final en medio de la pareja (unidad 3) retrocede y deja el emoji fuera.
        assert_eq!(cortar_utf16(t, 0, 3), "ab");
        // D-6: el inicio en medio de la pareja retrocede y mete el emoji entero.
        assert_eq!(cortar_utf16(t, 3, 5), "😀c");
        // Como `slice`: inicio >= fin o todo fuera, vacío.
        assert_eq!(cortar_utf16(t, 3, 3), "");
        assert_eq!(cortar_utf16(t, 5, 2), "");
        assert_eq!(cortar_utf16(t, 50, 60), "");
        // Inicio en medio de la pareja y fin en su borde: el emoji entra entero; con inicio = fin, vacío.
        assert_eq!(cortar_utf16("😀", 1, 2), "😀");
        assert_eq!(cortar_utf16("😀", 1, 1), "");
    }
}
