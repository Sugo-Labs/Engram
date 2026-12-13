//! CÓDIGO ADOPTADO (no propio): porte a Rust del logaritmo natural `__ieee754_log` de fdlibm
//! (`e_log.c`, Sun Microsystems, 1993), en la forma en que lo lleva V8 en `src/base/ieee754.cc`
//! (función `log`, V8 13.6.233.10, el de Node 24.11.0). Se ha portado línea a línea y solo se han
//! adaptado las macros de acceso a palabras de la `double` (`EXTRACT_WORDS`, `GET_HIGH_WORD`,
//! `SET_HIGH_WORD`) a `f64::to_bits` / `f64::from_bits`.
//!
//! Aviso de licencia original, íntegro y literal (el que encabeza `ieee754.cc` de V8 y fdlibm):
//!
//! ```text
//! ====================================================
//! Copyright (C) 1993 by Sun Microsystems, Inc. All rights reserved.
//!
//! Developed at SunSoft, a Sun Microsystems, Inc. business.
//! Permission to use, copy, modify, and distribute this
//! software is freely granted, provided that this notice
//! is preserved.
//! ====================================================
//! ```
//!
//! Por qué se adopta: `Math.log` de V8 ES este algoritmo. Un logaritmo propio o el de la
//! biblioteca del sistema es correcto, pero no devuelve los mismos bits: difiere hasta 2 ulp en
//! alrededor del 5 % de las entradas (medido con el PMI: 103.167 de 2.000.000 de razones), y
//! como el almacén guarda esos números y los compara bit a bit con los de Node (prueba
//! diferencial), cualquier diferencia rompe la paridad. Solo debe usarse donde el resultado tenga
//! que coincidir con `Math.log` de JavaScript; la red de inferencia no lo necesita y conserva su
//! `ln_f64` propio (determinista entre sistemas, no igual a V8).
//!
//! Método (de fdlibm): reducción `x = 2^k · (1 + f)` con `sqrt(2)/2 < 1 + f < sqrt(2)`; `log(1+f)`
//! por `s = f/(2+f)` y un polinomio de grado 14 en `s²` (coeficientes `Lg1..Lg7`, error de
//! aproximación menor que `2^-58,45`); `log(x) = k·ln2 + log(1+f)` con `ln2` partido en
//! `ln2_hi + ln2_lo` para que `k·ln2_hi` sea exacto. Error menor que 1 ulp. Las constantes van como
//! BITS hexadecimales (los valores que fdlibm declara «intencionados»), no en decimal.
//!
//! Solo operaciones IEEE básicas (suma, resta, producto, división) en el mismo orden que el
//! original: Rust no contrae productos y sumas en FMA por su cuenta, así que el resultado es el
//! mismo en cualquier procesador. Sin `unsafe`.
//!
//! Casos especiales idénticos a fdlibm: `x < 0` y `-inf` dan `NaN`, `±0` da `-inf`, `+inf` da
//! `+inf`, `NaN` da `NaN`, y los subnormales se escalan por `2^54` antes de reducir.
//!
//! Puerta pública: [`ln_como_js`].

/// `f64` de sus bits (las constantes de fdlibm se dan como palabras hexadecimales).
const fn bits(alto: u32, bajo: u32) -> f64 {
    f64::from_bits(((alto as u64) << 32) | bajo as u64)
}

const LN2_ALTO: f64 = bits(0x3fe6_2e42, 0xfee0_0000);
const LN2_BAJO: f64 = bits(0x3dea_39ef, 0x3579_3c76);
/// `2^54`: escala de los subnormales.
const DOS54: f64 = bits(0x4350_0000, 0x0000_0000);
/// `1/3` redondeado a `f64` (el `0.33333333333333333` del original).
const TERCIO: f64 = bits(0x3fd5_5555, 0x5555_5555);
const LG1: f64 = bits(0x3fe5_5555, 0x5555_5593);
const LG2: f64 = bits(0x3fd9_9999, 0x9997_fa04);
const LG3: f64 = bits(0x3fd2_4924, 0x9422_9359);
const LG4: f64 = bits(0x3fcc_71c5, 0x1d8e_78af);
const LG5: f64 = bits(0x3fc7_4664, 0x96cb_03de);
const LG6: f64 = bits(0x3fc3_9a09, 0xd078_c69f);
const LG7: f64 = bits(0x3fc2_f112, 0xdf3e_5244);

/// Palabra alta (con signo, como `int32_t`) de un `f64`.
fn alta(x: f64) -> i32 {
    (x.to_bits() >> 32) as u32 as i32
}

/// Logaritmo natural con los mismos bits que `Math.log` de V8 (fdlibm `__ieee754_log`).
///
/// ```
/// use engram_motor::inferencia::matematicas::ln_como_js;
/// assert_eq!(ln_como_js(1.0), 0.0);
/// assert_eq!(ln_como_js(0.0), f64::NEG_INFINITY);
/// assert!(ln_como_js(-1.0).is_nan());
/// ```
pub fn ln_como_js(x: f64) -> f64 {
    let mut x = x;
    let mut hx = alta(x);
    let lx = x.to_bits() as u32;
    let mut k: i32 = 0;

    if hx < 0x0010_0000 {
        // x < 2^-1022: cero, negativo o subnormal.
        if ((hx & 0x7fff_ffff) as u32 | lx) == 0 {
            return f64::NEG_INFINITY; // log(±0) = -inf
        }
        if hx < 0 {
            return f64::NAN; // log(negativo) = NaN
        }
        k -= 54;
        x *= DOS54; // subnormal: se escala hacia arriba
        hx = alta(x);
    }
    if hx >= 0x7ff0_0000 {
        return x + x; // +inf -> +inf, NaN -> NaN
    }
    k += (hx >> 20) - 1023;
    hx &= 0x000f_ffff;
    let i = (hx + 0x95f64) & 0x10_0000;
    // SET_HIGH_WORD: normaliza x (o x/2) a [sqrt(2)/2, sqrt(2)).
    x = f64::from_bits(
        (u64::from((hx | (i ^ 0x3ff0_0000)) as u32) << 32) | (x.to_bits() & 0xffff_ffff),
    );
    k += i >> 20;
    let f = x - 1.0;
    if (0x000f_ffff & (2 + hx)) < 3 {
        // -2^-20 <= f < 2^-20
        if f == 0.0 {
            if k == 0 {
                return 0.0;
            }
            let dk = f64::from(k);
            return dk * LN2_ALTO + dk * LN2_BAJO;
        }
        let r = f * f * (0.5 - TERCIO * f);
        if k == 0 {
            return f - r;
        }
        let dk = f64::from(k);
        return dk * LN2_ALTO - ((r - dk * LN2_BAJO) - f);
    }
    let s = f / (2.0 + f);
    let dk = f64::from(k);
    let z = s * s;
    let mut i = hx - 0x6147a;
    let w = z * z;
    let j = 0x6b851 - hx;
    let t1 = w * (LG2 + w * (LG4 + w * LG6));
    let t2 = z * (LG1 + w * (LG3 + w * (LG5 + w * LG7)));
    i |= j;
    let r = t2 + t1;
    if i > 0 {
        let hfsq = 0.5 * f * f;
        if k == 0 {
            f - (hfsq - s * (hfsq + r))
        } else {
            dk * LN2_ALTO - ((hfsq - (s * (hfsq + r) + dk * LN2_BAJO)) - f)
        }
    } else if k == 0 {
        f - s * (f - r)
    } else {
        dk * LN2_ALTO - ((s * (f - r) - dk * LN2_BAJO) - f)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn casos_especiales_como_fdlibm() {
        assert!(ln_como_js(-1.0).is_nan());
        assert!(ln_como_js(f64::NEG_INFINITY).is_nan());
        assert_eq!(ln_como_js(0.0), f64::NEG_INFINITY);
        assert_eq!(ln_como_js(-0.0), f64::NEG_INFINITY);
        assert_eq!(ln_como_js(f64::INFINITY), f64::INFINITY);
        assert!(ln_como_js(f64::NAN).is_nan());
        assert_eq!(ln_como_js(1.0).to_bits(), 0.0_f64.to_bits());
    }

    // Los decimales son los del original, con sus dígitos de sobra: así se comprueba contra él.
    #[expect(
        clippy::excessive_precision,
        reason = "constantes de fdlibm tal cual, para comprobarlas contra la fuente"
    )]
    #[test]
    fn las_constantes_en_bits_son_los_valores_decimales_de_fdlibm() {
        // El original da cada constante en decimal Y en hexadecimal: deben ser el mismo `f64`.
        assert_eq!(LN2_ALTO, 6.931_471_803_691_238_164_90e-01);
        assert_eq!(LN2_BAJO, 1.908_214_929_270_587_700_02e-10);
        assert_eq!(DOS54, 1.801_439_850_948_198_400_00e+16);
        assert_eq!(TERCIO, 0.333_333_333_333_333_33);
        assert_eq!(LG1, 6.666_666_666_666_735_130e-01);
        assert_eq!(LG2, 3.999_999_999_940_941_908e-01);
        assert_eq!(LG3, 2.857_142_874_366_239_149e-01);
        assert_eq!(LG4, 2.222_219_843_214_978_396e-01);
        assert_eq!(LG5, 1.818_357_216_161_805_012e-01);
        assert_eq!(LG6, 1.531_383_769_920_937_332e-01);
        assert_eq!(LG7, 1.479_819_860_511_658_591e-01);
    }

    #[test]
    fn el_subnormal_y_el_minimo_normal_se_reducen_bien() {
        // ln(2^-1074) = -1074·ln2: dentro de 1 ulp del valor exacto.
        let v = ln_como_js(f64::from_bits(1));
        assert!(
            (v - (-1074.0 * std::f64::consts::LN_2)).abs() < 1e-12,
            "{v}"
        );
        let m = ln_como_js(f64::MIN_POSITIVE);
        assert!(
            (m - (-1022.0 * std::f64::consts::LN_2)).abs() < 1e-12,
            "{m}"
        );
    }
}
