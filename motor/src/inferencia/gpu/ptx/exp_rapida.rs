//! Vía rápida de la exponencial en la gráfica (paso 18): da los MISMOS bits que
//! `matematicas::exp_f32` calculando solo en f32 y, cuando no puede asegurar el redondeo, deja
//! paso a la réplica en f64 de `comun::exp_f32`, que sigue siendo la única copia de la receta
//! del dueño. No es una segunda receta: es un atajo que DEMUESTRA (cota de [`DUDA`]) que su
//! resultado coincide con el del dueño, y si no puede demostrarlo no decide.
//!
//! Por qué: la réplica en f64 cuesta unas 17 operaciones de doble precisión por exponencial, y en
//! una gráfica de consumo la doble precisión va a 1/32-1/64 de la simple. Medida del paso 17:
//! unos 26 ms de los 41 de la atención de un recall de 30 documentos x 200 tokens.
//!
//! Receta, todo en f32 con `.rn` (`fma` es un único redondeo IEEE, igual en toda gráfica):
//! 1. `n = rint(x·256/ln2)` con el número mágico; `k = n >> 8`, `j = n & 255`.
//! 2. `r = x - n·ln2/256` como par `rh + rl`: `ln2/256 = L1 + L2 + L3`; `x - n·L1` es exacta
//!    (ver [`L1`]), `n·L2` se parte en dos con `fma` y la resta va por `TwoSum` (exacta).
//! 3. `E = 2^(j/256)·e^r` como par `hi + lo`: tabla en dos trozos `sh + sl` (derivada de la del
//!    dueño), Taylor hasta `r^4`, `sh·rh` partido con `fma` y `sh + sh·rh` por `Fast2Sum`.
//! 4. Decisión por monotonía del redondeo: `R+ = hi ⊕ (lo ⊕ D)` y `R- = hi ⊕ (lo ⊖ D)`; si
//!    coinciden, el redondeo del valor del dueño es ese (cota en [`DUDA`]).
//! 5. Resultado `R·2^k`, sumando `k` al campo exponente: exacto, porque con `|x| < 64` es
//!    `|k| <= 93` y ni `R` ni `R·2^k` son subnormales.
//!
//! Tabla en vídeo (dueño de la disposición: [`tabla`]): las 256 `u64` de `TABLA_BITS` que usa la
//! réplica en f64 y detrás 256 pares `(sh, sl)` de f32. Un solo búfer: el núcleo no cambia de
//! firma.

use super::emisor::{d, e, p, r, Clase, Nucleo, Reg};
use super::reales::hex_f32;
use crate::inferencia::matematicas::exponencial::{
    C3, C4, DESPLAZAMIENTO, LIMITE_ACOTADO, PASO, PASO_ALTO, PASO_BAJO, PUNTOS_POR_UNIDAD,
    TABLA_BITS,
};

/// `256/ln2` del dueño en f32 (error relativo `2^-24`: solo elige `n`, no afecta a la exactitud).
const INVERSO: f32 = PUNTOS_POR_UNIDAD as f32;

/// `1,5·2^23`: sumarlo y restarlo redondea un f32 al entero más cercano (empates al par) para
/// `|t| < 2^22`; aquí `|t| < 64·369,4 < 2^15`. Los bits de `t + MAGICO` menos los de `MAGICO`
/// son ese entero.
const MAGICO: f32 = 12_582_912.0;

/// Primer trozo de `ln2/256` (el f32 más cercano). `x - n·L1` es EXACTA: `n·L1` es múltiplo de
/// `2^-32` y `x` también si `|x| >= 2^-9`, y la diferencia (`|r| + |n|·|L - L1| < 2^-9`) cabe en
/// 23 bits; si `|x| < 2^-9`, `n` es -1, 0 o 1 y el mismo argumento vale con `2^-33`.
const L1: f32 = PASO as f32;

/// Segundo trozo: `ln2/256 - L1` en f32, desde los dos trozos en f64 del dueño (la resta
/// `PASO_ALTO - L1` es exacta en f64).
const L2: f32 = ((PASO_ALTO - L1 as f64) + PASO_BAJO) as f32;

/// Tercer trozo: lo que queda (`|L3| < 2^-57`); sin él, `|n|·|L - L1 - L2|` llegaría a `2^-42,5`.
const L3: f32 = (((PASO_ALTO - L1 as f64) - L2 as f64) + PASO_BAJO) as f32;

/// `1/6` y `1/24` del dueño en f32 (su error pesa `2^-55` como mucho).
const C3_F32: f32 = C3 as f32;
const C4_F32: f32 = C4 as f32;

/// Margen de duda `D = 2^-38`, en la escala de `E = e^x·2^-k` (que cae en `[0,998; 1,998]`).
///
/// Cota: el dueño da `Y` con `|Y·2^-k - E| <= 2^-46·E` (reducción de un paso
/// `2^-46,7`, tabla `2^-49`, Taylor `2^-54`, redondeos f64 `2^-52`). Aquí `a`, `TwoSum`,
/// `Fast2Sum` y las partes de error con `fma` son exactos; `r` queda a `2^-56`; Taylor y los
/// términos omitidos (`sl·r^2`, `rl^2`) suman menos de `2^-43,9`; el polinomio en f32 `2^-41,4`
/// (`sh < 2`); los redondeos de `w`, `Tsm`, `lo1` y `lo` `2^-41`; la tabla en dos trozos
/// `2^-46`. Total `|hi + lo - E| <= 2^-40`, y frente al dueño `<= 2^-40 + 2^-45`. Como
/// `|lo| < 2^-18`, `lo ⊕ D` redondea con error `<= 2^-43`: basta `D >= 2^-39,8`, y `2^-38` deja
/// un margen de 3,5 veces. Si `R+ == R-`, el redondeo al más cercano (monótono) del valor del
/// dueño, que está entre los dos extremos, es ese mismo.
const DUDA: f32 = f32::from_bits((127 - 38) << 23);

/// Entradas de la tabla del dueño.
const ENTRADAS: usize = TABLA_BITS.len();

/// Dónde empiezan los pares `(sh, sl)` dentro del búfer, en bytes.
const BYTES_HASTA_PARES: usize = ENTRADAS * 8;

/// Búfer de la exponencial que sube `TablasGpu`: `TABLA_BITS` tal cual y, detrás, por cada `j`,
/// `sh = 2^(j/256)` del dueño redondeado a f32 en los 32 bits bajos y `sl` (lo que le falta, la
/// resta es exacta en f64) en los altos, que es el orden de memoria de un `ld.v2.f32`.
pub(in crate::inferencia::gpu) fn tabla() -> Vec<u64> {
    let mut t = TABLA_BITS.to_vec();
    for (j, bits) in (0u64..).zip(TABLA_BITS) {
        let s = f64::from_bits(bits.wrapping_add(j << DESPLAZAMIENTO));
        let alto = s as f32;
        let bajo = (s - f64::from(alto)) as f32;
        t.push(u64::from(alto.to_bits()) | (u64::from(bajo.to_bits()) << 32));
    }
    t
}

/// Lo que decide la vía rápida: `valor` y el predicado `lenta`, cierto si no puede asegurar los
/// bits (fuera de `|x| < LIMITE_ACOTADO`, NaN incluido, o con duda de redondeo). Con `lenta`
/// cierto, `valor` no significa nada.
pub(super) struct Rapida {
    pub(super) valor: Reg,
    pub(super) lenta: Reg,
}

/// Emite la vía rápida para `x`. Sin ramas y sin fallos para cualquier entrada: con `x` fuera de
/// rango las cuentas dan basura que `lenta` descarta, y el índice de la tabla es siempre `n & 255`.
/// `tabla` es la dirección del búfer de [`tabla`].
pub(super) fn decidir(k: &mut Nucleo, x: Reg, tabla: Reg) -> Rapida {
    // 1. n = rint(x·256/ln2), k y j.
    let inverso = k.const_f32(INVERSO);
    let t = k.mul_f32(x, inverso);
    let magico = k.const_f32(MAGICO);
    let tm = k.suma_f32(t, magico);
    let nf = k.resta_f32(tm, magico);
    let bits_tm = r!(k, "mov.b32 {}, {tm}");
    let bits_magico = MAGICO.to_bits();
    let n = r!(k, "sub.s32 {}, {bits_tm}, {bits_magico}");

    // 2. r = rh + rl = x - n·(L1 + L2 + L3).
    let menos_l1 = k.const_f32(-L1);
    let a = k.fma_f32(nf, menos_l1, x);
    let menos_l2 = k.const_f32(-L2);
    let p_alto = k.mul_f32(nf, menos_l2);
    let menos_p_alto = k.neg_f32(p_alto);
    let p_bajo = k.fma_f32(nf, menos_l2, menos_p_alto);
    let (rh, error) = dos_sumas(k, a, p_alto);
    let menos_l3 = k.const_f32(-L3);
    let resto = k.suma_f32(error, p_bajo);
    let rl = k.fma_f32(nf, menos_l3, resto);

    // Par (sh, sl) de 2^(j/256).
    let j = r!(k, "and.b32 {}, {n}, 255");
    let desplazamiento = d!(k, "mul.wide.u32 {}, {j}, 8");
    let direccion = d!(k, "add.s64 {}, {tabla}, {desplazamiento}");
    let [sh, sl] = k.regs::<2>(Clase::F32);
    e!(
        k,
        "ld.global.nc.v2.f32 {{{sh}, {sl}}}, [{direccion}+{BYTES_HASTA_PARES}]"
    );

    // 3. Taylor de e^rh - 1 - rh: c = rh^2·(1/2 + rh·(1/6 + rh/24)).
    let c4 = k.const_f32(C4_F32);
    let c3 = k.const_f32(C3_F32);
    let medio = k.const_f32(0.5);
    let f = k.fma_f32(rh, c4, c3);
    let f = k.fma_f32(rh, f, medio);
    let cuadrado = k.mul_f32(rh, rh);
    let c = k.mul_f32(cuadrado, f);
    // sh·rh = ph + pe exacto.
    let ph = k.mul_f32(sh, rh);
    let menos_ph = k.neg_f32(ph);
    let pe = k.fma_f32(sh, rh, menos_ph);
    // Términos pequeños: sh·(c + rl·(1 + rh)) + sl·(1 + rh).
    let w = k.fma_f32(rl, rh, rl);
    let w = k.suma_f32(w, c);
    let v = k.fma_f32(sl, rh, sl);
    let pequenos = k.fma_f32(sh, w, v);
    let lo1 = k.suma_f32(pe, pequenos);
    // hi + e = sh + ph exacto (Fast2Sum: |sh| >= 1 > |ph|).
    let hi = k.suma_f32(sh, ph);
    let z = k.resta_f32(hi, sh);
    let e_hi = k.resta_f32(ph, z);
    let lo = k.suma_f32(e_hi, lo1);

    // 4. Decisión: los dos extremos del intervalo redondean igual.
    let duda = k.const_f32(DUDA);
    let lo_mas = k.suma_f32(lo, duda);
    let lo_menos = k.resta_f32(lo, duda);
    let r_mas = k.suma_f32(hi, lo_mas);
    let r_menos = k.suma_f32(hi, lo_menos);
    let absoluto = k.abs_f32(x);
    let limite = hex_f32(LIMITE_ACOTADO);
    let acotado = p!(k, "setp.lt.f32 {}, {absoluto}, {limite}");
    let lenta = p!(k, "setp.neu.or.f32 {}, {r_mas}, {r_menos}, !{acotado}");

    // 5. R·2^k sumando k al exponente.
    let bits_r = r!(k, "mov.b32 {}, {r_mas}");
    let exponente = r!(k, "shr.s32 {}, {n}, 8");
    let exponente = r!(k, "shl.b32 {}, {exponente}, 23");
    let bits = r!(k, "add.s32 {}, {bits_r}, {exponente}");
    let valor = k.bits_a_f32(bits);
    Rapida { valor, lenta }
}

/// `TwoSum` de Knuth: `s + e = a + b` EXACTO para cualesquiera `a` y `b` finitos (seis
/// operaciones, sin suponer cuál es mayor; en la reducción no se sabe).
fn dos_sumas(k: &mut Nucleo, a: Reg, b: Reg) -> (Reg, Reg) {
    let s = k.suma_f32(a, b);
    let b_virtual = k.resta_f32(s, a);
    let a_virtual = k.resta_f32(s, b_virtual);
    let error_b = k.resta_f32(b, b_virtual);
    let error_a = k.resta_f32(a, a_virtual);
    let error = k.suma_f32(error_a, error_b);
    (s, error)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Los trozos de `ln2/256` cumplen lo que exige la demostración: `L1` es el f32 más cercano
    /// (múltiplo de `2^-32`), y los tres juntos reproducen los dos trozos del dueño con error
    /// por debajo de `2^-80`.
    #[test]
    fn los_trozos_de_ln2_entre_256() {
        let ulp_l1 = f64::from(L1) - f64::from(f32::from_bits(L1.to_bits() - 1));
        assert_eq!(ulp_l1, 2f64.powi(-32));
        assert!((PASO - f64::from(L1)).abs() <= 2f64.powi(-33));
        assert!(f64::from(L2).abs() <= 2f64.powi(-33));
        assert!(f64::from(L3).abs() < 2f64.powi(-57));
        // (L1 + L2 + L3) - (PASO_ALTO + PASO_BAJO), con las restas exactas en f64.
        let resto = ((PASO_ALTO - f64::from(L1)) - f64::from(L2)) - f64::from(L3) + PASO_BAJO;
        assert!(resto.abs() < 2f64.powi(-80), "{resto:e}");
    }

    /// Los pares `(sh, sl)` reproducen la tabla del dueño: `sh` es su redondeo a f32 y `sl` lo
    /// que falta, con `|sl| <= 2^-24` y error del par por debajo de `2^-48`.
    #[test]
    fn la_tabla_lleva_la_del_dueno_y_sus_pares() {
        let t = tabla();
        assert_eq!(t.len(), 2 * ENTRADAS);
        assert_eq!(&t[..ENTRADAS], &TABLA_BITS[..]);
        for (j, par) in (0u64..).zip(&t[ENTRADAS..]) {
            let s = f64::from_bits(TABLA_BITS[j as usize].wrapping_add(j << DESPLAZAMIENTO));
            let sh = f32::from_bits(*par as u32);
            let sl = f32::from_bits((*par >> 32) as u32);
            assert_eq!(sh, s as f32, "j = {j}");
            assert!(f64::from(sl).abs() <= 2f64.powi(-24), "j = {j}");
            assert!(
                (f64::from(sh) + f64::from(sl) - s).abs() < 2f64.powi(-48),
                "j = {j}"
            );
        }
    }

    #[test]
    fn el_margen_es_2_a_la_menos_38() {
        assert_eq!(f64::from(DUDA), 2f64.powi(-38));
        assert_eq!(MAGICO, 1.5 * 2f32.powi(23));
    }
}
