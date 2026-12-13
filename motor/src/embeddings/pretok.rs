//! Pre-tokenizador "qwen2": trocea el texto en «palabras» previas al BPE.
//!
//! Reproduce el troceo de llama.cpp para `tokenizer.ggml.pre = "qwen2"`. Ojo: llama.cpp
//! NO ejecuta el regex de `tokenizer.json`, sino un autómata escrito a mano equivalente
//! (`unicode_regex_split_custom_qwen2` en `unicode.cpp`); aquí se replica ESE autómata
//! rama a rama, porque la paridad que se mide es contra llama.cpp (y por tanto contra
//! los vectores ya guardados), incluidas sus esquinas (p. ej. un espacio final suelto
//! sale como trozo propio por la rama de puntuación).
//!
//! Regex de referencia:
//! `(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+`

use super::unicode::{es_blanco, es_letra, es_numero};

/// Clases Unicode que consulta el autómata. `dentro` = la posición existe en el texto:
/// llama.cpp devuelve banderas vacías fuera de rango y eso corta los bucles de las ramas.
#[derive(Clone, Copy, Default)]
struct Clase {
    letra: bool,
    numero: bool,
    blanco: bool,
    dentro: bool,
}

fn clase(cs: &[char], p: usize) -> Clase {
    match cs.get(p) {
        Some(&c) => Clase {
            letra: es_letra(c),
            numero: es_numero(c),
            blanco: es_blanco(c),
            dentro: true,
        },
        None => Clase::default(),
    }
}

/// Minúscula de un carácter para las contracciones (`'S` → `'s`). Solo se compara contra
/// letras ASCII, así que basta con el primer carácter del mapeo de `std`.
fn baja(c: Option<char>) -> Option<char> {
    c.and_then(|c| c.to_lowercase().next())
}

/// Trocea `texto` en «palabras» previas al BPE, devolviendo rebanadas del propio texto.
pub fn trocear_qwen2(texto: &str) -> Vec<&str> {
    let cs: Vec<char> = texto.chars().collect();
    // Byte de inicio de cada codepoint (más el final) para convertir posiciones en rebanadas.
    let mut byte: Vec<usize> = texto.char_indices().map(|(b, _)| b).collect();
    byte.push(texto.len());
    let mut trozos = Vec::new();
    let mut pos = 0usize;
    while pos < cs.len() {
        let fin = fin_trozo(&cs, pos);
        trozos.push(&texto[byte[pos]..byte[fin]]);
        pos = fin;
    }
    trozos
}

/// Final (exclusivo, en codepoints) del trozo que empieza en `pos`. Cada rama avanza al
/// menos un codepoint, como en llama.cpp, donde el trozo previo siempre acaba en `pos`.
fn fin_trozo(cs: &[char], pos: usize) -> usize {
    let n = cs.len();
    let c = cs[pos];
    let f = clase(cs, pos);

    // (?i:'s|'t|'re|'ve|'m|'ll|'d)
    if c == '\'' && pos + 1 < n {
        let c1 = baja(cs.get(pos + 1).copied());
        if matches!(c1, Some('s' | 't' | 'm' | 'd')) {
            return pos + 2;
        }
        if pos + 2 < n {
            let c2 = baja(cs.get(pos + 2).copied());
            if matches!(
                (c1, c2),
                (Some('r'), Some('e')) | (Some('v'), Some('e')) | (Some('l'), Some('l'))
            ) {
                return pos + 3;
            }
        }
    }

    // [^\r\n\p{L}\p{N}]?\p{L}+
    if !(c == '\r' || c == '\n' || f.numero) && (f.letra || clase(cs, pos + 1).letra) {
        let mut p = pos + 1;
        while clase(cs, p).letra {
            p += 1;
        }
        return p;
    }

    // \p{N} (de uno en uno: qwen2 no agrupa dígitos, a diferencia de llama3 {1,3})
    if f.numero {
        return pos + 1;
    }

    // <espacio>?[^\s\p{L}\p{N}]+[\r\n]*  (fuera de rango las banderas son vacías y cortan)
    let mut f2 = if c == ' ' { clase(cs, pos + 1) } else { f };
    if !(f2.blanco || f2.letra || f2.numero) && f.dentro {
        let mut p = pos + usize::from(c == ' ');
        while !(f2.blanco || f2.letra || f2.numero) && f2.dentro {
            p += 1;
            f2 = clase(cs, p);
        }
        while matches!(cs.get(p), Some('\r' | '\n')) {
            p += 1;
        }
        return p;
    }

    let mut nb = 0usize;
    let mut fin_rn = 0usize;
    while clase(cs, pos + nb).blanco {
        if matches!(cs[pos + nb], '\r' | '\n') {
            fin_rn = pos + nb + 1;
        }
        nb += 1;
    }
    if fin_rn > 0 {
        // \s*[\r\n]+
        fin_rn
    } else if nb > 1 && pos + nb < n {
        // \s+(?!\S): el último blanco se queda para pegarse a la palabra siguiente
        pos + nb - 1
    } else if nb > 0 {
        // \s+
        pos + nb
    } else {
        // Sin coincidencia: un codepoint suelto.
        pos + 1
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn troceo_basico() {
        assert_eq!(trocear_qwen2("Hola, mundo"), vec!["Hola", ",", " mundo"]);
        assert_eq!(trocear_qwen2("I'm 42"), vec!["I", "'m", " ", "4", "2"]);
        assert_eq!(trocear_qwen2("a   b"), vec!["a", "  ", " b"]);
        assert_eq!(trocear_qwen2("x\n\ny"), vec!["x", "\n\n", "y"]);
        assert_eq!(trocear_qwen2("fin "), vec!["fin", " "]);
        assert!(trocear_qwen2("").is_empty());
    }

    #[test]
    fn los_trozos_reconstruyen_el_texto() {
        for t in [
            "¿Qué tal? 😀 fn main() { x += 1; }\r\n\t日本語 ٣٤",
            "  \n  ",
            "'''",
        ] {
            assert_eq!(trocear_qwen2(t).concat(), t);
        }
    }
}
