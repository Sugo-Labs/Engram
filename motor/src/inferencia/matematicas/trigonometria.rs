//! Seno y coseno deterministas para `f32` (cualquier valor finito).
//!
//! Dos pasos, ambos en `f64` y solo con sumas y productos IEEE:
//! 1. Reducción de rango `x = n·(π/2) + r`, `|r| <= π/4`.
//!    - `|x| <= 1e6`: Cody-Waite con `π/2` partido en cuatro trozos (los de fdlibm; los tres
//!      primeros tienen 33 bits significativos, así que `n · trozo` es exacta para
//!      `n < 2^20`). El error absoluto de `r` es de unos `1e-32 · n` más el redondeo de la
//!      última resta, o sea relativo a `r` de `~2e-16` incluso con `r` pequeñísimo.
//!    - `|x| > 1e6`: Payne-Hanek con aritmética entera. `x = m·2^e` (`m` de 24 bits) y
//!      `x·(2/π) mod 4` se obtiene multiplicando `m` por una ventana de 128 bits de la
//!      expansión binaria de `2/π` colocada según `e`; el producto envuelve módulo `2^128`,
//!      que es justo descartar los múltiplos de 4. Quedan 126 bits de fracción: sobra para
//!      que `r` tenga error relativo `~2e-16` aunque `x` esté pegadísimo a un múltiplo de
//!      `π/2`. Es el camino lento (bucle de 128 bits) y la red no lo recorre jamás
//!      (posiciones RoPE de pocos miles); existe para que `sin` y `cos` sean totales y
//!      con la misma garantía en todo `f32`.
//! 2. Series de Taylor de `sin r` (hasta `r^17`) y `cos r` (hasta `r^16`): con `|r| <= π/4`
//!    el primer término omitido vale `~1e-19` y `~2e-18`, bajo medio ulp de `f64`.
//!
//! Redondear después a `f32` da el valor correctamente redondeado salvo a menos de `1e-8` ulp
//! de un empate, o sea error menor que 0,5 ulp más una cantidad despreciable.

use std::f64::consts::FRAC_PI_2;

/// Por encima de este módulo se usa Payne-Hanek (con Cody-Waite `n` llegaría a `2^20` y las
/// multiplicaciones `n · trozo` dejarían de ser exactas).
const LIMITE_CODY_WAITE: f32 = 1.0e6;

/// `2/π`.
const DOS_ENTRE_PI: f64 = std::f64::consts::FRAC_2_PI;

/// `π/2` en trozos de fdlibm (escritos como bits, exactos): `PIO2_1 + PIO2_2 + PIO2_3 + PIO2_3T = π/2`
/// con error `< 1e-48`. Valen 1,5707963267341256, 6,077100506303966e-11, 2,022266248711166e-21 y
/// 8,478427660368900e-32.
const PIO2_1: f64 = f64::from_bits(0x3ff9_21fb_5440_0000);
const PIO2_2: f64 = f64::from_bits(0x3dd0_b461_1a60_0000);
const PIO2_3: f64 = f64::from_bits(0x3ba3_198a_2e00_0000);
const PIO2_3T: f64 = f64::from_bits(0x397b_839a_2520_49c1);

/// `1.5 · 2^52`: redondeo al entero más cercano sin función de redondeo (ver `exponencial`).
const REDONDEO_MAGICO: f64 = 6_755_399_441_055_744.0;

/// Términos de la serie del seno tras `r`: `-1/3!, +1/5!, ..., +1/17!` (alterna el signo).
const TERMINOS_SENO: usize = 8;
/// Términos de la serie del coseno tras `1`: `-1/2!, +1/4!, ..., +1/16!`.
const TERMINOS_COSENO: usize = 8;

const COEF_SENO: [f64; TERMINOS_SENO] = coeficientes(3);
const COEF_COSENO: [f64; TERMINOS_COSENO] = coeficientes(2);

/// Coeficientes `(-1)^(i+1) / (inicio + 2i)!`: el factorial es exacto en `f64` hasta `22!` y
/// la división constante está correctamente redondeada.
const fn coeficientes<const N: usize>(inicio: usize) -> [f64; N] {
    let mut tabla = [0.0; N];
    let mut i = 0;
    while i < N {
        let mut factorial = 1.0_f64;
        let mut j = 2;
        while j <= inicio + 2 * i {
            factorial *= j as f64;
            j += 1;
        }
        let signo = if i % 2 == 0 { -1.0 } else { 1.0 };
        tabla[i] = signo / factorial;
        i += 1;
    }
    tabla
}

/// Los primeros 256 bits de la parte fraccionaria de `2/π` (`0,A2F9836E4E44...` en hex), en
/// palabras de 64 bits de más a menos significativa. Con `e <= 104` (el mayor exponente de
/// una `f32`, menos 23) la ventana de 128 bits llega al bit `104 + 127 = 231`: sobra.
const DOS_ENTRE_PI_BITS: [u64; 4] = [
    0xA2F9_836E_4E44_1529,
    0xFC27_57D1_F534_DDC0,
    0xDB62_9599_3C43_9041,
    0xFE51_63AB_DEBB_C561,
];

/// Bit número `j` de la expansión binaria de `2/π` (`j = 1` es el primero tras la coma).
/// Fuera de `1..=256` vale 0: para `j <= 0` es la parte entera (`2/π < 1`).
fn bit_de_dos_entre_pi(j: i32) -> u128 {
    if !(1..=256).contains(&j) {
        return 0;
    }
    let i = (j - 1) as usize;
    u128::from((DOS_ENTRE_PI_BITS[i / 64] >> (63 - i % 64)) & 1)
}

/// Ventana de 128 bits de `2/π` que empieza en el bit `j0`: el bit `j0` es el más
/// significativo del resultado.
fn ventana_de_dos_entre_pi(j0: i32) -> u128 {
    let mut acumulado = 0u128;
    for t in 0..128 {
        acumulado = (acumulado << 1) | bit_de_dos_entre_pi(j0 + t);
    }
    acumulado
}

/// Payne-Hanek para `x > LIMITE_CODY_WAITE` (finito, normal). Devuelve `(n, r)` con
/// `x = n·(π/2) + r` y `|r| <= π/4`.
fn reducir_grande(x: f32) -> (i64, f64) {
    let bits = x.to_bits();
    let mantisa = u128::from((bits & 0x007f_ffff) | 0x0080_0000);
    // `x = mantisa · 2^e`.
    let e = ((bits >> 23) & 0xff) as i32 - 150;
    // Los bits de `2/π` con posición `j <= e - 2` aportan múltiplos de 4: no importan módulo 4.
    let ventana = ventana_de_dos_entre_pi(e - 1);
    // `mantisa · ventana · 2^-126 = x·(2/π)` módulo 4. Envolver a 128 bits descarta justo los
    // múltiplos de 4.
    let producto = mantisa.wrapping_mul(ventana);
    let entero = (producto >> 126) as i64;
    // Fracción con 128 bits fraccionarios; si pasa de 1/2 se redondea hacia el entero
    // siguiente y la fracción pasa a ser negativa (el complemento a dos de `i128` ya lo es).
    let fraccion = producto << 2;
    let n = entero + (fraccion >> 127) as i64;
    let con_signo = fraccion as i128;
    // 2^-128, exacta.
    let r = (con_signo as f64) * f64::from_bits(0x37f0_0000_0000_0000) * FRAC_PI_2;
    (n, r)
}

/// Reducción de `x >= 0` finito: `(n, r)` con `x = n·(π/2) + r`, `|r| <= π/4` (aprox.).
#[inline]
fn reducir(x: f32) -> (i64, f64) {
    if x > LIMITE_CODY_WAITE {
        return reducir_grande(x);
    }
    let x = x as f64;
    let kf = (x * DOS_ENTRE_PI + REDONDEO_MAGICO) - REDONDEO_MAGICO;
    // Cada resta es exacta o casi: `kf · PIO2_i` es exacta (33 bits por 20) y se resta de un
    // valor que ya perdió los bits altos, de modo que el error no crece con `k`.
    let t = x - kf * PIO2_1;
    let t = t - kf * PIO2_2;
    let t = t - kf * PIO2_3;
    (kf as i64, t - kf * PIO2_3T)
}

/// `sin r` para `|r| <= π/4`.
#[inline]
fn seno_nucleo(r: f64) -> f64 {
    let r2 = r * r;
    let mut p = COEF_SENO[TERMINOS_SENO - 1];
    let mut i = TERMINOS_SENO - 1;
    while i > 0 {
        i -= 1;
        p = p * r2 + COEF_SENO[i];
    }
    r + r * r2 * p
}

/// `cos r` para `|r| <= π/4`.
#[inline]
fn coseno_nucleo(r: f64) -> f64 {
    let r2 = r * r;
    let mut p = COEF_COSENO[TERMINOS_COSENO - 1];
    let mut i = TERMINOS_COSENO - 1;
    while i > 0 {
        i -= 1;
        p = p * r2 + COEF_COSENO[i];
    }
    1.0 + r2 * p
}

/// `sin(x)` en `f32`, determinista, con error menor que 1 ulp para todo `f32` finito.
///
/// Casos especiales como la norma: `±0` conserva su signo, `NaN` y `±inf` dan `NaN`.
pub fn sin_f32(x: f32) -> f32 {
    if !x.is_finite() {
        return f32::NAN;
    }
    if x == 0.0 {
        return x;
    }
    let (n, r) = reducir(x.abs());
    let v = match n & 3 {
        0 => seno_nucleo(r),
        1 => coseno_nucleo(r),
        2 => -seno_nucleo(r),
        _ => -coseno_nucleo(r),
    };
    (if x < 0.0 { -v } else { v }) as f32
}

/// `cos(x)` en `f32`, determinista, con error menor que 1 ulp para todo `f32` finito.
///
/// Casos especiales como la norma: `NaN` y `±inf` dan `NaN`.
pub fn cos_f32(x: f32) -> f32 {
    if !x.is_finite() {
        return f32::NAN;
    }
    let (n, r) = reducir(x.abs());
    (match n & 3 {
        0 => coseno_nucleo(r),
        1 => -seno_nucleo(r),
        2 => -coseno_nucleo(r),
        _ => seno_nucleo(r),
    }) as f32
}

/// `(sin x, cos x)` con UNA sola reducción de rango: es lo que pide la tabla de rotaciones
/// de RoPE (ambas del mismo ángulo). Cada componente es idéntica bit a bit a la de
/// [`sin_f32`] y [`cos_f32`] por separado.
pub fn seno_coseno_f32(x: f32) -> (f32, f32) {
    if !x.is_finite() {
        return (f32::NAN, f32::NAN);
    }
    let (n, r) = reducir(x.abs());
    let (s, c) = (seno_nucleo(r), coseno_nucleo(r));
    let (seno, coseno) = match n & 3 {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    };
    let seno = if x == 0.0 {
        x as f64
    } else if x < 0.0 {
        -seno
    } else {
        seno
    };
    (seno as f32, coseno as f32)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn coeficientes_de_taylor() {
        assert_eq!(COEF_SENO[0], -1.0 / 6.0);
        assert_eq!(COEF_SENO[1], 1.0 / 120.0);
        assert_eq!(COEF_COSENO[0], -0.5);
        assert_eq!(COEF_COSENO[1], 1.0 / 24.0);
        assert_eq!(COEF_COSENO[TERMINOS_COSENO - 1], 1.0 / 20_922_789_888_000.0);
    }

    /// Los trozos de `π/2` suman `π/2` con el error de `f64` y cada uno es la continuación
    /// del anterior (comprobación barata de que ningún dígito de las constantes está mal; el
    /// error fino lo cubre la prueba exhaustiva contra la `libm`).
    #[test]
    fn trozos_de_pi_medios() {
        assert!((PIO2_1 + PIO2_2 + PIO2_3 - FRAC_PI_2).abs() < 2.0e-16);
        // Los trozos 1, 2 y 3 tienen ceros en los bits bajos: `k·trozo` exacto para `k < 2^20`.
        for t in [PIO2_1, PIO2_2, PIO2_3] {
            assert_eq!(t.to_bits() & 0x1f_ffff, 0, "{t:e}");
        }
    }

    #[test]
    fn casos_especiales() {
        assert_eq!(sin_f32(0.0).to_bits(), 0.0f32.to_bits());
        assert_eq!(sin_f32(-0.0).to_bits(), (-0.0f32).to_bits());
        assert_eq!(cos_f32(0.0), 1.0);
        assert_eq!(cos_f32(-0.0), 1.0);
        for v in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(sin_f32(v).is_nan());
            assert!(cos_f32(v).is_nan());
            let (s, c) = seno_coseno_f32(v);
            assert!(s.is_nan() && c.is_nan());
        }
        let (s, c) = seno_coseno_f32(-0.0);
        assert_eq!(s.to_bits(), (-0.0f32).to_bits());
        assert_eq!(c, 1.0);
        // Subnormal: sin x = x, cos x = 1.
        let t = f32::from_bits(5);
        assert_eq!(sin_f32(t), t);
        assert_eq!(sin_f32(-t), -t);
        assert_eq!(cos_f32(t), 1.0);
    }

    #[test]
    fn valores_conocidos() {
        let pi = std::f32::consts::PI;
        assert!((sin_f32(pi / 6.0) - 0.5).abs() < 1.0e-7);
        assert!((cos_f32(pi / 3.0) - 0.5).abs() < 1.0e-7);
        assert_eq!(sin_f32(1.0), 0.841_470_96);
        assert_eq!(cos_f32(1.0), 0.540_302_3);
        // Cuadrantes y signo de la entrada.
        assert_eq!(sin_f32(-1.0), -sin_f32(1.0));
        assert_eq!(cos_f32(-1.0), cos_f32(1.0));
        assert!(sin_f32(4.0) < 0.0 && cos_f32(4.0) < 0.0);
        assert!(sin_f32(2.0) > 0.0 && cos_f32(2.0) < 0.0);
    }

    #[test]
    fn la_pareja_es_igual_que_por_separado() {
        for i in -2000..2000 {
            let x = i as f32 * 0.713;
            let (s, c) = seno_coseno_f32(x);
            assert_eq!(s.to_bits(), sin_f32(x).to_bits(), "sin {x}");
            assert_eq!(c.to_bits(), cos_f32(x).to_bits(), "cos {x}");
        }
        for x in [1.0e6f32, 1.000_001e6, 3.0e7, 1.0e20, f32::MAX] {
            let (s, c) = seno_coseno_f32(x);
            assert_eq!(s.to_bits(), sin_f32(x).to_bits(), "sin {x}");
            assert_eq!(c.to_bits(), cos_f32(x).to_bits(), "cos {x}");
        }
    }

    #[test]
    fn camino_grande_cerca_de_la_libm() {
        // Contra el `f64` del sistema (error `~1e-16`): suficiente para detectar un dígito
        // equivocado de la tabla de `2/π`, que daría errores de orden 1.
        let mut x = 1.000_001e6_f32;
        while x < 3.0e38 {
            let (s, c) = (sin_f32(x) as f64, cos_f32(x) as f64);
            let (es, ec) = ((x as f64).sin(), (x as f64).cos());
            assert!((s - es).abs() < 2.0e-7 * es.abs().max(1.0e-3), "sin {x}");
            assert!((c - ec).abs() < 2.0e-7 * ec.abs().max(1.0e-3), "cos {x}");
            x *= 1.173;
        }
    }
}
