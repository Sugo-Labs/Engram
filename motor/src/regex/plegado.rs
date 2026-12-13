//! Pliegue de mayúsculas de la bandera `i` (modo JavaScript sin `u`).
//!
//! Por qué es propio y no `to_lowercase`: JavaScript sin `u` NO usa el pliegue simple
//! de Unicode sino `Canonicalize` (ECMA-262, 22.2.2.7.3): cada carácter se compara por
//! su mayúscula (`toUpperCase`), con dos excepciones que dejan el carácter como está:
//! que la mayúscula ocupe más de una unidad UTF-16 (`ß` pasa a `SS`) o que convierta un
//! carácter no ASCII en uno ASCII (`ſ` pasaría a `S` y `ı` a `I`). Un pliegue "correcto"
//! según Unicode casaría `ſ` con `s`; Node no.
//!
//! Los caracteres fuera del plano básico (emojis, signos de Deseret...) no se pliegan: en
//! JavaScript sin `u` son dos sustitutos sueltos y los sustitutos no tienen mayúscula.
//!
//! Puerta pública: [`canonicalizar`], [`equivalentes`].

use std::collections::HashMap;
use std::sync::OnceLock;

/// Mayúscula canónica de un carácter según `Canonicalize` de JavaScript sin `u`.
///
/// Idempotente salvo en casos patológicos, y NO es lo mismo que `to_uppercase`:
/// devuelve el propio carácter cuando el pliegue lo sacaría de ASCII o lo
/// convertiría en varios caracteres.
pub fn canonicalizar(c: char) -> char {
    let cp = c as u32;
    if cp < 0x80 {
        return c.to_ascii_uppercase();
    }
    if cp > 0xFFFF {
        return c;
    }
    let mut mayusculas = c.to_uppercase();
    let (Some(u), None) = (mayusculas.next(), mayusculas.next()) else {
        return c;
    };
    // Una mayúscula fuera del plano básico ocuparía dos unidades UTF-16: JS devuelve `ch`.
    if (u as u32) > 0xFFFF || (u as u32) < 0x80 {
        return c;
    }
    u
}

/// Tabla inversa: mayúscula canónica -> caracteres del plano básico que la comparten.
/// Se construye una sola vez (65.000 conversiones, unos milisegundos) y solo cuando un
/// patrón con `i` necesita comparar un carácter no ASCII contra una clase.
fn tabla_inversa() -> &'static HashMap<u32, Vec<u32>> {
    static TABLA: OnceLock<HashMap<u32, Vec<u32>>> = OnceLock::new();
    TABLA.get_or_init(|| {
        let mut mapa: HashMap<u32, Vec<u32>> = HashMap::new();
        for cp in 0x80..=0xFFFFu32 {
            let Some(c) = char::from_u32(cp) else {
                continue;
            };
            let canon = canonicalizar(c) as u32;
            if canon != cp {
                mapa.entry(canon).or_default().push(cp);
            }
        }
        mapa
    })
}

/// Todos los caracteres que `Canonicalize` iguala a `c`, incluido el propio `c`.
///
/// Sirve a las clases con `i`: JavaScript acepta `ch` si EXISTE un miembro `a` de la
/// clase con `Canonicalize(a) == Canonicalize(ch)`. Enumerar la clase entera sería
/// absurdo para `[^a]` o `\W`; es mucho más barato enumerar las pocas variantes de `ch`.
pub fn equivalentes(c: char) -> Vec<char> {
    let canon = canonicalizar(c);
    let mut salida = vec![c];
    if canon != c {
        salida.push(canon);
    }
    // Los ASCII solo se igualan entre sí (la regla "no ASCII -> ASCII" lo garantiza).
    if (c as u32) < 0x80 {
        let otra = if c.is_ascii_lowercase() {
            c.to_ascii_uppercase()
        } else {
            c.to_ascii_lowercase()
        };
        if otra != c && otra != canon {
            salida.push(otra);
        }
        return salida;
    }
    if let Some(grupo) = tabla_inversa().get(&(canon as u32)) {
        for cp in grupo {
            if let Some(x) = char::from_u32(*cp) {
                if !salida.contains(&x) {
                    salida.push(x);
                }
            }
        }
    }
    salida
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn ascii_y_latin() {
        assert_eq!(canonicalizar('a'), 'A');
        assert_eq!(canonicalizar('Z'), 'Z');
        assert_eq!(canonicalizar('é'), 'É');
        assert_eq!(canonicalizar('ÿ'), 'Ÿ');
    }

    #[test]
    fn excepciones_de_javascript() {
        // ß -> "SS" (dos caracteres): se queda como está.
        assert_eq!(canonicalizar('ß'), 'ß');
        // ſ (s larga) y ı (i sin punto) subirían a ASCII: se quedan.
        assert_eq!(canonicalizar('ſ'), 'ſ');
        assert_eq!(canonicalizar('ı'), 'ı');
        // El signo Kelvin ya es mayúscula: no se pliega con la k.
        assert_eq!(canonicalizar('\u{212A}'), '\u{212A}');
    }

    #[test]
    fn fuera_del_plano_basico_no_se_pliega() {
        assert_eq!(canonicalizar('\u{10428}'), '\u{10428}');
    }

    #[test]
    fn equivalentes_incluye_todas_las_variantes() {
        let eq = equivalentes('σ');
        assert!(eq.contains(&'σ') && eq.contains(&'ς') && eq.contains(&'Σ'));
        let k = equivalentes('k');
        assert!(k.contains(&'K') && !k.contains(&'\u{212A}'));
    }
}
