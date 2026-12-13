//! Logaritmo natural en `f64` y potencia en `f32`, deterministas.
//!
//! `ln` se reduce a `x = 2^e · m` con `m` en `[sqrt(2)/2, sqrt(2))` y se evalúa
//! `ln m = 2·atanh(s)`, `s = (m - 1)/(m + 1)`, con `|s| <= 0,1716`: la serie de `atanh` en
//! `s²` converge a razón 0,0294 y diez términos dejan un error de `2e-17` en relativo. Con
//! `m` cerca de 1 la resta `m - 1` es exacta (Sterbenz), de modo que el resultado conserva
//! sus dígitos relativos incluso para `x` pegado a 1.
//!
//! La potencia es `exp(y · ln|x|)` en `f64` redondeada a `f32`: el exponente tiene un error
//! absoluto de unos `|y·ln x| · 3e-16` (menos de `3e-14` para cualquier resultado que no sea
//! ya `0` o `inf` en `f32`), o sea error relativo del resultado por debajo de `3e-14`, siete
//! órdenes de magnitud bajo el ulp de `f32`.

use super::exponencial::{exp_f64, LN2_ALTO, LN2_BAJO};

/// Términos de la serie de `atanh`: `1/3, 1/5, ..., 1/21`.
const TERMINOS: usize = 10;

/// `INVERSOS_IMPARES[i] = 1 / (2i + 3)`, calculados al compilar (división correctamente
/// redondeada).
const INVERSOS_IMPARES: [f64; TERMINOS] = inversos_impares();

const fn inversos_impares() -> [f64; TERMINOS] {
    let mut tabla = [0.0; TERMINOS];
    let mut i = 0;
    while i < TERMINOS {
        tabla[i] = 1.0 / (2 * i + 3) as f64;
        i += 1;
    }
    tabla
}

/// `ln x` en `f64`, determinista, con error relativo menor que `1e-15`.
///
/// Casos especiales como la norma: `NaN` y `x < 0` dan `NaN`, `±0` da `-inf`, `+inf` da
/// `+inf`, y los subnormales se tratan como cualquier otro positivo.
pub fn ln_f64(x: f64) -> f64 {
    if x.is_nan() || x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 {
        return f64::NEG_INFINITY;
    }
    if x == f64::INFINITY {
        return x;
    }
    // Un subnormal no tiene la mantisa normalizada: multiplicar por 2^54 (exacto) lo sube al
    // rango normal y se compensa restando 54 al exponente.
    let (x, sesgo) = if x < f64::MIN_POSITIVE {
        (x * 18_014_398_509_481_984.0, -54i64)
    } else {
        (x, 0)
    };
    let bits = x.to_bits();
    let mut e = ((bits >> 52) & 0x7ff) as i64 - 1023 + sesgo;
    // Mantisa en [1, 2) con el exponente puesto a 0.
    let mut m = f64::from_bits((bits & 0x000f_ffff_ffff_ffff) | (1023u64 << 52));
    if m > std::f64::consts::SQRT_2 {
        // Dividir entre 2 es exacto y deja `m` en [sqrt(2)/2, sqrt(2)): `s` queda acotado.
        m *= 0.5;
        e += 1;
    }
    let s = (m - 1.0) / (m + 1.0);
    let s2 = s * s;
    let mut p = INVERSOS_IMPARES[TERMINOS - 1];
    let mut i = TERMINOS - 1;
    while i > 0 {
        i -= 1;
        p = p * s2 + INVERSOS_IMPARES[i];
    }
    let ln_m = 2.0 * s + 2.0 * s * s2 * p;
    let ef = e as f64;
    ef * LN2_ALTO + (ln_m + ef * LN2_BAJO)
}

/// ¿Es `y` un entero y, si lo es, es impar? `(es_entero, es_impar)`.
///
/// Por encima de `2^24` todo `f32` es un entero par: no hace falta mirar más.
fn paridad(y: f32) -> (bool, bool) {
    if y.abs() >= 16_777_216.0 {
        return (true, false);
    }
    let n = y as i32;
    if n as f32 == y {
        (true, n & 1 == 1)
    } else {
        (false, false)
    }
}

/// `x^y` en `f32`, determinista, con error menor que 1 ulp.
///
/// Casos especiales como la norma (C99, Anexo F): `x^±0 = 1` y `1^y = 1` para cualquier `y`
/// (también `NaN`); `x < 0` con `y` no entero da `NaN`; `±0` e `±inf` como base y `±inf` como
/// exponente siguen la tabla de la norma (signo según la paridad de `y`); cualquier otro
/// `NaN` da `NaN`.
pub fn potencia_f32(x: f32, y: f32) -> f32 {
    if y == 0.0 || x == 1.0 {
        return 1.0;
    }
    if x.is_nan() || y.is_nan() {
        return f32::NAN;
    }
    let (es_entero, es_impar) = paridad(y);
    // `x` negativo (o -0) cambia el signo del resultado si `y` es un entero impar.
    let signo = if x.is_sign_negative() && es_impar {
        -1.0
    } else {
        1.0
    };
    if x == 0.0 {
        return signo * if y < 0.0 { f32::INFINITY } else { 0.0 };
    }
    if y.is_infinite() {
        let a = x.abs();
        return if a == 1.0 {
            1.0
        } else if (a > 1.0) == (y > 0.0) {
            f32::INFINITY
        } else {
            0.0
        };
    }
    if x.is_infinite() {
        return signo * if y < 0.0 { 0.0 } else { f32::INFINITY };
    }
    if x < 0.0 && !es_entero {
        return f32::NAN;
    }
    let z = y as f64 * ln_f64(x.abs() as f64);
    signo * exp_f64(z) as f32
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn ln_casos_especiales() {
        assert!(ln_f64(f64::NAN).is_nan());
        assert!(ln_f64(-1.0).is_nan());
        assert_eq!(ln_f64(0.0), f64::NEG_INFINITY);
        assert_eq!(ln_f64(-0.0), f64::NEG_INFINITY);
        assert_eq!(ln_f64(f64::INFINITY), f64::INFINITY);
        assert_eq!(ln_f64(1.0), 0.0);
        // Subnormal más pequeño: ln(2^-1074) = -744,44...
        assert!((ln_f64(f64::from_bits(1)) + 744.440_071_921_381_3).abs() < 1.0e-12);
        assert!((ln_f64(f64::MAX) - 709.782_712_893_384).abs() < 1.0e-12);
    }

    #[test]
    fn ln_cerca_de_la_de_std() {
        for i in 1..20_000 {
            let x = i as f64 * 0.013_7;
            let (a, b) = (ln_f64(x), x.ln());
            let tol = 2.0e-15 * b.abs().max(1.0e-3);
            assert!((a - b).abs() <= tol, "ln({x}): {a} frente a {b}");
        }
        // Pegado a 1 el error relativo se mantiene.
        for d in [1.0e-3, 1.0e-6, 1.0e-9, 1.0e-12] {
            let x = 1.0 + d;
            let (a, b) = (ln_f64(x), x.ln());
            assert!(((a - b) / b).abs() < 3.0e-15, "ln(1+{d}): {a} frente a {b}");
        }
    }

    #[test]
    fn potencia_valores_exactos_y_rope() {
        assert_eq!(potencia_f32(2.0, 10.0), 1024.0);
        assert_eq!(potencia_f32(10.0, -2.0), 0.01);
        assert_eq!(potencia_f32(-2.0, 3.0), -8.0);
        assert_eq!(potencia_f32(-2.0, 2.0), 4.0);
        assert_eq!(potencia_f32(4.0, 0.5), 2.0);
        // La base de rotación de Qwen3 elevada al paso de RoPE.
        let p = potencia_f32(1_000_000.0, -2.0 / 128.0);
        let esperado = (1_000_000.0_f64).powf(-2.0 / 128.0) as f32;
        assert!((p - esperado).abs() <= esperado * 1.2e-7, "{p} {esperado}");
    }

    #[test]
    fn potencia_tabla_de_la_norma() {
        let inf = f32::INFINITY;
        let nan = f32::NAN;
        assert_eq!(potencia_f32(nan, 0.0), 1.0);
        assert_eq!(potencia_f32(1.0, nan), 1.0);
        assert!(potencia_f32(nan, 2.0).is_nan());
        assert!(potencia_f32(2.0, nan).is_nan());
        assert!(potencia_f32(-2.0, 0.5).is_nan());
        assert_eq!(potencia_f32(0.0, -3.0), inf);
        assert_eq!(potencia_f32(-0.0, -3.0), -inf);
        assert_eq!(potencia_f32(-0.0, -2.0), inf);
        assert_eq!(potencia_f32(0.0, 3.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(potencia_f32(-0.0, 3.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(potencia_f32(-0.0, 2.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(potencia_f32(-inf, 3.0), -inf);
        assert_eq!(potencia_f32(-inf, 2.0), inf);
        assert_eq!(potencia_f32(-inf, -3.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(potencia_f32(-inf, -2.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(potencia_f32(inf, -1.0), 0.0);
        assert_eq!(potencia_f32(inf, 1.0), inf);
        assert_eq!(potencia_f32(2.0, inf), inf);
        assert_eq!(potencia_f32(2.0, -inf), 0.0);
        assert_eq!(potencia_f32(0.5, inf), 0.0);
        assert_eq!(potencia_f32(0.5, -inf), inf);
        assert_eq!(potencia_f32(-1.0, inf), 1.0);
        assert_eq!(potencia_f32(-1.0, 3.0), -1.0);
        // Desbordamiento y subdesbordamiento.
        assert_eq!(potencia_f32(10.0, 39.0), inf);
        assert_eq!(potencia_f32(10.0, -50.0), 0.0);
        assert_eq!(potencia_f32(-10.0, 39.0), -inf);
    }
}
