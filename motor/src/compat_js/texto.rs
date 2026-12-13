//! Operaciones de texto de JavaScript: `trim`, `toLowerCase`, el colapso de espacios y el relleno
//! (`padEnd`/`padStart`).

/// ¿Es `c` un espacio según la clase `\s` de JavaScript (y por tanto según `trim`)?
///
/// Por qué no `char::is_whitespace`: JavaScript cuenta además U+FEFF (marca de orden de
/// bytes) y NO cuenta U+0085 (NEL), que Rust sí considera espacio. La decisión vive en la tabla
/// `\s` de `regex::clases` (dueña única, también para el motor de expresiones): `trim` y
/// `replace(/\s+/g, ...)` la comparten por aquí.
pub fn es_espacio_js(c: char) -> bool {
    crate::regex::clases::es_espacio(c)
}

/// `String.prototype.trim` de JavaScript.
///
/// Por qué no `str::trim`: JavaScript recorta además U+FEFF (marca de orden de
/// bytes) y NO recorta U+0085 (NEL), que Rust sí considera espacio. Un token o un
/// ámbito con uno de esos caracteres en el borde se interpretaría distinto que en Node.
pub fn recortar_js(texto: &str) -> &str {
    texto.trim_matches(es_espacio_js)
}

/// `texto.replace(/\s+/g, ' ')`: cada racha de espacios de JavaScript pasa a un único espacio.
///
/// Por qué existe: el extracto de la sonda de lección colapsa los saltos de línea y las
/// sangrías del texto de un turno para que quepa en una línea del recordatorio.
pub fn colapsar_espacios_js(texto: &str) -> String {
    let mut salida = String::with_capacity(texto.len());
    let mut en_racha = false;
    for c in texto.chars() {
        if es_espacio_js(c) {
            if !en_racha {
                salida.push(' ');
                en_racha = true;
            }
        } else {
            salida.push(c);
            en_racha = false;
        }
    }
    salida
}

/// `String.prototype.toLowerCase`: la conversión Unicode completa (incluidos los
/// casos especiales como la sigma final y `İ`), igual que el motor de JavaScript.
pub fn a_minusculas(texto: &str) -> String {
    texto.to_lowercase()
}

/// `texto.padEnd(ancho)`: rellena con espacios por la derecha hasta `ancho` unidades UTF-16 (el
/// ancho de JavaScript, no el de caracteres: un emoji cuenta 2). Si ya llega, no recorta.
pub fn rellenar_der_js(texto: &str, ancho: usize) -> String {
    let n = super::utf16::longitud_utf16(texto);
    format!("{texto}{}", " ".repeat(ancho.saturating_sub(n)))
}

/// `texto.padStart(ancho)`: como [`rellenar_der_js`] pero por la izquierda.
pub fn rellenar_izq_js(texto: &str, ancho: usize) -> String {
    let n = super::utf16::longitud_utf16(texto);
    format!("{}{texto}", " ".repeat(ancho.saturating_sub(n)))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn recorte_como_javascript() {
        assert_eq!(recortar_js("\u{FEFF} x \u{A0}"), "x");
        assert_eq!(recortar_js("\u{85}x\u{85}"), "\u{85}x\u{85}");
        assert_eq!(recortar_js("  "), "");
    }

    #[test]
    fn relleno_por_unidades_utf16() {
        assert_eq!(rellenar_der_js("ab", 4), "ab  ");
        assert_eq!(rellenar_izq_js("ab", 4), "  ab");
        // El emoji ocupa 2 unidades UTF-16 (1 carácter): el ancho es el de JavaScript.
        assert_eq!(rellenar_der_js("🧠", 4), "🧠  ");
        assert_eq!(rellenar_izq_js("largo", 2), "largo");
    }

    #[test]
    fn colapso_de_espacios() {
        assert_eq!(colapsar_espacios_js("a \n\t b\u{A0}\u{FEFF}c"), "a b c");
        assert_eq!(colapsar_espacios_js("\u{85}  x"), "\u{85} x");
        assert_eq!(colapsar_espacios_js(""), "");
        assert_eq!(colapsar_espacios_js("   "), " ");
    }
}
