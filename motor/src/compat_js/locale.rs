//! `a.localeCompare(b)` de JavaScript para texto ASCII.
//!
//! Por qué existe: Node desempata con `localeCompare` listas de topics, entidades y ámbitos
//! (clústeres de topics, puentes del grafo, contadores de ámbito). El orden de ICU NO es el de
//! los puntos de código (`std`): la puntuación va antes que los dígitos, estos antes que las
//! letras, y las letras se comparan sin distinguir caja salvo en desempate (minúscula primero).
//! Un `sort()` por bytes daría clústeres en otro orden que el de Node.
//!
//! Alcance (divergencia aceptada, ver MIGRACION.md): se reproduce ICU para ASCII, que cubre los
//! topics (minúsculas con guiones), las entidades normalizadas y los nombres de carpeta de los
//! ámbitos. Si cualquiera de los dos textos contiene algo que no es ASCII, el orden cae a puntos
//! de código: ICU ordenaría con sus tablas de intercalación completas, que no se reproducen sin
//! dependencias. La tabla de orden primario se obtuvo ordenando los 128 caracteres con el propio
//! `localeCompare` de Node y la prueba diferencial lo contrasta con miles de pares al azar.
//!
//! Puerta pública: [`comparar_locale`].

use std::cmp::Ordering;

/// Orden primario de ICU para ASCII visible (los caracteres de control, salvo `\t \n \v \f \r`,
/// y DEL son «ignorables»: no cuentan). Las letras se listan solo en minúscula (la caja es
/// desempate terciario).
const ORDEN_PRIMARIO: &str =
    "\t\n\u{b}\u{c}\r _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789abcdefghijklmnopqrstuvwxyz";

/// Peso primario de un carácter ASCII, o `None` si es ignorable.
fn peso(c: char) -> Option<usize> {
    ORDEN_PRIMARIO.find(c.to_ascii_lowercase())
}

/// Compara dos textos como `a.localeCompare(b)`; ver el alcance en la cabecera del módulo.
pub fn comparar_locale(a: &str, b: &str) -> Ordering {
    if !a.is_ascii() || !b.is_ascii() {
        return a.cmp(b);
    }
    // Nivel primario: secuencia de pesos sin los ignorables, la más corta gana si es prefijo.
    let pa: Vec<(usize, bool)> = a
        .chars()
        .filter_map(|c| peso(c).map(|p| (p, c.is_ascii_uppercase())))
        .collect();
    let pb: Vec<(usize, bool)> = b
        .chars()
        .filter_map(|c| peso(c).map(|p| (p, c.is_ascii_uppercase())))
        .collect();
    let primario = pa.iter().map(|x| x.0).cmp(pb.iter().map(|x| x.0));
    if primario != Ordering::Equal {
        return primario;
    }
    // Nivel terciario (misma secuencia primaria, así que las longitudes coinciden): la
    // primera diferencia de caja decide y la minúscula va antes.
    pa.iter().map(|x| x.1).cmp(pb.iter().map(|x| x.1))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn orden_de_icu_en_ascii() {
        assert_eq!(comparar_locale("a-b", "ab"), Ordering::Less);
        assert_eq!(comparar_locale("a", "A"), Ordering::Less);
        assert_eq!(comparar_locale("A", "b"), Ordering::Less);
        assert_eq!(comparar_locale("9", "a"), Ordering::Less);
        assert_eq!(comparar_locale("x\u{1}", "x"), Ordering::Equal);
        assert_eq!(comparar_locale("ab", "AB"), Ordering::Less);
    }
}
