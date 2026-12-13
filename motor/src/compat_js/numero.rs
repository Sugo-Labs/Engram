//! Números de JavaScript: `Number(texto)`, `parseFloat`, `parseInt(texto, 10)`, `toFixed`,
//! `Math.round` y `Number.isInteger`.

use super::cadena::a_cadena_js;
use super::texto::{es_espacio_js, recortar_js};
use crate::json::{numero_a_texto, Valor};

/// Convierte una cadena como lo hace `Number(cadena)`; `NaN` si no es un número.
///
/// Por qué no `str::parse::<f64>`: JavaScript trata la cadena vacía o de solo
/// espacios como `0` (Rust la rechaza), acepta los prefijos `0x`/`0o`/`0b` sin signo
/// (Rust no) y rechaza `inf`, `nan` e `infinity` en minúsculas (Rust los acepta). Un
/// ajuste de ventana de re-arme (`ENGRAM_TAP_REARM_MIN=" "`) cambia de significado
/// según cuál de las dos reglas se aplique.
///
/// Los enteros con prefijo se acumulan en `u128` mientras caben y en `f64` después;
/// por encima de 2^128 el redondeo puede diferir en el último bit del de V8, y a esa
/// magnitud ningún llamador de hooks lo distingue.
pub fn numero_js(texto: &str) -> f64 {
    let t = recortar_js(texto);
    if t.is_empty() {
        return 0.0;
    }
    let b = t.as_bytes();
    if b.len() > 2 && b[0] == b'0' {
        let base = match b[1] {
            b'x' | b'X' => Some(16),
            b'o' | b'O' => Some(8),
            b'b' | b'B' => Some(2),
            _ => None,
        };
        if let Some(base) = base {
            return entero_en_base(&t[2..], base);
        }
    }
    let (signo, resto) = match b[0] {
        b'+' => (1.0, &t[1..]),
        b'-' => (-1.0, &t[1..]),
        _ => (1.0, t),
    };
    if resto == "Infinity" {
        return signo * f64::INFINITY;
    }
    if !es_decimal_valido(resto) {
        return f64::NAN;
    }
    // La gramática ya está validada: `parse` solo hace el redondeo correcto.
    resto.parse::<f64>().map_or(f64::NAN, |v| signo * v)
}

/// `Number(valor)` de un valor JSON: número tal cual, booleano 0/1, `null` 0 y todo lo demás por su
/// cadena (`Number([7])` es 7 y `Number({})` es `NaN`). Un campo AUSENTE (`undefined`) lo decide
/// quien llama con `NaN`. Único dueño de la coerción: el juez del canario y `admin.serves` la
/// comparten.
pub fn a_numero_js(valor: &Valor) -> f64 {
    match valor {
        Valor::Numero(n) => *n,
        Valor::Booleano(b) => f64::from(u8::from(*b)),
        Valor::Nulo => 0.0,
        otro => numero_js(&a_cadena_js(otro)),
    }
}

/// `parseFloat(texto)`: lee el MAYOR prefijo que sea un número decimal (tras los espacios
/// iniciales), ignora el resto y da `NaN` si no hay ninguno.
///
/// Por qué no `Number()`/`parse::<f64>`: `parseFloat("0.5abc")` es 0,5 (`Number` daría `NaN`),
/// `parseFloat("")` es `NaN` (`Number` daría 0) y no reconoce prefijos `0x`. La configuración de
/// la recuperación lee así sus diales de entorno, y un valor con basura detrás (`"0.9x"`) debe
/// comportarse como en Node. `Infinity` con signo opcional se reconoce; `inf`/`nan` no.
pub fn analizar_flotante_js(texto: &str) -> f64 {
    let t = texto.trim_start_matches(es_espacio_js);
    let (signo, resto) = match t.as_bytes().first() {
        Some(b'+') => (1.0, &t[1..]),
        Some(b'-') => (-1.0, &t[1..]),
        _ => (1.0, t),
    };
    if resto.starts_with("Infinity") {
        return signo * f64::INFINITY;
    }
    let b = resto.as_bytes();
    let entera = cuenta_digitos(b, 0);
    let mut i = entera;
    let mut fraccion = 0;
    if i < b.len() && b[i] == b'.' {
        fraccion = cuenta_digitos(b, i + 1);
        // El punto solo se consume si va con dígitos a un lado: `.e3` no es un número.
        if entera + fraccion > 0 {
            i += 1 + fraccion;
        }
    }
    if entera + fraccion == 0 {
        return f64::NAN;
    }
    let mantisa_entera = if entera == 0 { "0" } else { &resto[..entera] };
    let mantisa_fraccion = if fraccion == 0 {
        "0"
    } else {
        &resto[entera + 1..entera + 1 + fraccion]
    };
    let mut exponente = String::from("0");
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let digitos = cuenta_digitos(b, j);
        if digitos > 0 {
            exponente = resto[i + 1..j + digitos].to_string();
        }
    }
    // La gramática ya está validada: `parse` solo hace el redondeo correcto.
    format!("{mantisa_entera}.{mantisa_fraccion}e{exponente}")
        .parse::<f64>()
        .map_or(f64::NAN, |v| signo * v)
}

/// `parseInt(texto, 10)`: signo opcional y los dígitos decimales iniciales; `NaN` sin dígitos.
///
/// Devuelve `f64` (como `Number`): por encima de 2^53 el valor es el doble más cercano, igual que
/// V8. A diferencia del `parse_int` de `config`, que da un `i64` o un error tipado para los
/// diales que `HookConfig` valida, aquí se conserva la semántica cruda de JavaScript porque los
/// llamadores deciden qué hacer con `NaN` (p. ej. caer al valor por defecto).
pub fn analizar_entero_js(texto: &str) -> f64 {
    let t = texto.trim_start_matches(es_espacio_js);
    let (signo, resto) = match t.as_bytes().first() {
        Some(b'+') => (1.0, &t[1..]),
        Some(b'-') => (-1.0, &t[1..]),
        _ => (1.0, t),
    };
    let digitos = cuenta_digitos(resto.as_bytes(), 0);
    if digitos == 0 {
        return f64::NAN;
    }
    resto[..digitos]
        .parse::<f64>()
        .map_or(f64::NAN, |v| signo * v)
}

/// Dígitos en `base` (2, 8 o 16) sin signo; cualquier otro carácter da `NaN`.
fn entero_en_base(digitos: &str, base: u32) -> f64 {
    let mut exacto: Option<u128> = Some(0);
    let mut aprox = 0.0_f64;
    for c in digitos.chars() {
        let Some(d) = c.to_digit(base) else {
            return f64::NAN;
        };
        exacto = exacto
            .and_then(|a| a.checked_mul(base as u128))
            .and_then(|a| a.checked_add(d as u128));
        aprox = aprox * base as f64 + d as f64;
    }
    exacto.map_or(aprox, |a| a as f64)
}

/// `digitos [. digitos?] | . digitos`, con exponente opcional (sin signo ni espacios).
fn es_decimal_valido(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    let entera = cuenta_digitos(b, i);
    i += entera;
    let mut fraccion = 0;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        fraccion = cuenta_digitos(b, i);
        i += fraccion;
    }
    if entera + fraccion == 0 {
        return false;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let exp = cuenta_digitos(b, i);
        if exp == 0 {
            return false;
        }
        i += exp;
    }
    i == b.len()
}

fn cuenta_digitos(b: &[u8], desde: usize) -> usize {
    b[desde..].iter().take_while(|c| c.is_ascii_digit()).count()
}

/// Máximo de decimales que admite `Number.prototype.toFixed`.
const MAX_DECIMALES_FIJO: usize = 100;

/// Decimales que bastan para el desarrollo decimal EXACTO de cualquier `f64` (el menor
/// subnormal tiene 1074 cifras fraccionarias): con tanta precisión Rust no redondea nada.
const DECIMALES_EXACTOS: usize = 1100;

/// `x.toFixed(decimales)` de JavaScript.
///
/// Por qué no `format!("{:.n}")`: la especificación manda elegir el entero `n` más cercano a
/// `x · 10^f` y, si hay dos igual de cercanos (un empate EXACTO del valor binario, como
/// `1.25` o `2.5`), el MAYOR; Rust lleva los empates al par (`1.25` da `1.2`). Aquí se
/// toma el desarrollo decimal exacto del doble y se redondea «la mitad hacia arriba» sobre
/// él, que es lo que hace V8. El signo se trata aparte (la especificación redondea el valor
/// absoluto): `-0.04.toFixed(1)` es `"-0.0"` y `-0` da `"0.0"`.
///
/// `decimales` por encima de 100 se recorta a 100 (JavaScript lanza `RangeError`; ningún
/// llamador real se acerca). `NaN` y los infinitos, y los valores de magnitud ≥ 1e21, dan
/// el texto de `Number::toString`, como la especificación.
pub fn a_fijo_js(x: f64, decimales: usize) -> String {
    let decimales = decimales.min(MAX_DECIMALES_FIJO);
    if !x.is_finite() || x.abs() >= 1e21 {
        return numero_a_texto(x);
    }
    let exacto = format!("{:.*}", DECIMALES_EXACTOS, x.abs());
    let (entera, fraccion) = exacto.split_once('.').unwrap_or((exacto.as_str(), ""));
    let mut cifras: Vec<u8> = entera
        .bytes()
        .chain(fraccion.bytes().take(decimales))
        .collect();
    // La cifra siguiente decide: 5 o más sube (el 5 exacto es el empate, y gana el mayor).
    let sube = fraccion
        .as_bytes()
        .get(decimales)
        .is_some_and(|&c| c >= b'5');
    if sube {
        let mut i = cifras.len();
        loop {
            if i == 0 {
                cifras.insert(0, b'1');
                break;
            }
            i -= 1;
            if cifras[i] == b'9' {
                cifras[i] = b'0';
            } else {
                cifras[i] += 1;
                break;
            }
        }
    }
    let corte = cifras.len() - decimales;
    let mut salida = String::with_capacity(cifras.len() + 2);
    if x < 0.0 {
        salida.push('-');
    }
    salida.push_str(&String::from_utf8_lossy(&cifras[..corte]));
    if decimales > 0 {
        salida.push('.');
        salida.push_str(&String::from_utf8_lossy(&cifras[corte..]));
    }
    salida
}

/// Valor numérico de una celda que puede ser `null` al entrar en la aritmética de JavaScript:
/// `null` vale `+0` (`ToNumber(null)`), así que `x * null` es `x * 0` (y no «sin dato»).
pub fn numero_nulable_js(celda: Option<f64>) -> f64 {
    celda.unwrap_or(0.0)
}

/// `Number.MAX_SAFE_INTEGER` (2^53 - 1): el mayor entero que un `f64` representa sin pérdida.
///
/// Único dueño del valor: un id, un contador o un tamaño por encima no vuelve idéntico tras
/// `JSON.parse`/`JSON.stringify` en el cliente, así que cada validador que acota «entero seguro»
/// lo pide aquí en vez de teclear el literal (tres copias previas podían divergir).
pub const ENTERO_SEGURO_JS: f64 = 9_007_199_254_740_991.0;

/// `Number.isInteger(x)`: un número finito sin parte fraccionaria (`1e300` lo es; `NaN`, los
/// infinitos y `1.5` no).
///
/// Único dueño de la comprobación: todo sitio que valide «entero» como lo hace Node se la pide
/// a esta función y añade SU cota (≥ 1, ≥ 0, ≤ 2^53-1...), que es otra regla en cada sitio.
pub fn es_entero_js(x: f64) -> bool {
    x.is_finite() && x.fract() == 0.0
}

/// `Math.min(a, b)` de JavaScript: un `NaN` en cualquiera de los dos CONTAGIA el resultado
/// (`f64::min` lo ignoraría y devolvería el otro, cambiando un umbral roto por uno válido).
pub fn minimo_js(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// `Math.round(x)` de JavaScript: el entero más cercano y, en un empate, el que está más
/// cerca de +∞ (`2.5` da `3` y `-2.5` da `-2`; `f64::round` los aleja del cero).
///
/// Se calcula con `floor` y la diferencia exacta (no con `floor(x + 0.5)`, que falla en
/// `0.49999999999999994`). `NaN`, infinitos y enteros se devuelven tal cual.
pub fn redondear_js(x: f64) -> f64 {
    if !x.is_finite() || x == x.trunc() {
        return x;
    }
    let abajo = x.floor();
    if x - abajo >= 0.5 {
        abajo + 1.0
    } else {
        abajo
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn a_fijo_como_javascript() {
        // Empates exactos del valor binario: sube (Rust daría el par).
        assert_eq!(a_fijo_js(1.25, 1), "1.3");
        assert_eq!(a_fijo_js(0.125, 2), "0.13");
        assert_eq!(a_fijo_js(2.5, 0), "3");
        assert_eq!(a_fijo_js(-2.5, 0), "-3");
        assert_eq!(a_fijo_js(-1.25, 1), "-1.3");
        // Casi-empates del valor binario: manda el valor exacto.
        assert_eq!(a_fijo_js(1.005, 2), "1.00");
        assert_eq!(a_fijo_js(8.345, 2), "8.35");
        assert_eq!(a_fijo_js(0.1, 20), "0.10000000000000000555");
        // Acarreos, signos y ceros.
        assert_eq!(a_fijo_js(9.95, 1), "9.9");
        assert_eq!(a_fijo_js(99.96, 1), "100.0");
        assert_eq!(a_fijo_js(0.0, 1), "0.0");
        assert_eq!(a_fijo_js(-0.0, 1), "0.0");
        assert_eq!(a_fijo_js(-0.04, 1), "-0.0");
        assert_eq!(a_fijo_js(5.0, 0), "5");
        assert_eq!(a_fijo_js(0.5, 0), "1");
        assert_eq!(a_fijo_js(1.45, 1), "1.4");
        // Magnitudes grandes y no finitos: `Number::toString`.
        assert_eq!(a_fijo_js(1e21, 2), "1e+21");
        assert_eq!(
            a_fijo_js(123456789012345680000.0, 2),
            "123456789012345683968.00"
        );
        assert_eq!(a_fijo_js(f64::NAN, 1), "NaN");
        assert_eq!(a_fijo_js(f64::NEG_INFINITY, 1), "-Infinity");
    }

    #[test]
    fn es_entero_como_number_is_integer() {
        for si in [0.0, -0.0, 1.0, -1.0, 9_007_199_254_740_992.0, 1e300, -7.0] {
            assert!(es_entero_js(si), "{si} es entero");
        }
        for no in [
            1.5,
            -0.5,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            1e-300,
        ] {
            assert!(!es_entero_js(no), "{no} no es entero");
        }
    }

    #[test]
    fn redondeo_como_javascript() {
        assert_eq!(redondear_js(2.5), 3.0);
        assert_eq!(redondear_js(-2.5), -2.0);
        assert_eq!(redondear_js(975.5), 976.0);
        assert_eq!(redondear_js(0.49999999999999994), 0.0);
        assert_eq!(redondear_js(-0.5), 0.0);
        assert_eq!(redondear_js(-0.51), -1.0);
        assert_eq!(redondear_js(7.0), 7.0);
        assert!(redondear_js(f64::NAN).is_nan());
        assert_eq!(redondear_js(f64::INFINITY), f64::INFINITY);
    }

    #[test]
    fn casos_conocidos() {
        assert_eq!(numero_js(""), 0.0);
        assert_eq!(numero_js(" \t "), 0.0);
        assert_eq!(numero_js(" 12 "), 12.0);
        assert_eq!(numero_js("0x10"), 16.0);
        assert_eq!(numero_js("0b101"), 5.0);
        assert_eq!(numero_js("0o17"), 15.0);
        assert_eq!(numero_js("1e3"), 1000.0);
        assert_eq!(numero_js(".5"), 0.5);
        assert_eq!(numero_js("5."), 5.0);
        assert_eq!(numero_js("-Infinity"), f64::NEG_INFINITY);
        assert!(numero_js("-0x10").is_nan());
        assert!(numero_js("0x").is_nan());
        assert!(numero_js("inf").is_nan());
        assert!(numero_js("1_0").is_nan());
        assert!(numero_js("abc").is_nan());
        assert!(numero_js("1e").is_nan());
        assert!(numero_js(".").is_nan());
        assert!(numero_js("+").is_nan());
    }
}
