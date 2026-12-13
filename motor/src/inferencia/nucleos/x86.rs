//! Núcleos x86-64 (AVX2, AVX-VNNI, FMA, F16C). Su `unsafe` (intrínsecos SIMD) vive aquí;
//! la inferencia lo confina además en `hilos`, `nucleos/mod.rs` y `gpu/` (cada uno con su `SAFETY`).
//!
//! Política de `unsafe`: las funciones con `#[target_feature]` son seguras de escribir
//! (los intrínsecos sin punteros ya lo son desde que el atributo se estabilizó); solo
//! quedan `unsafe` (a) las cargas/almacenes de memoria, que reciben REFERENCIAS a arrays
//! de tamaño fijo y por tanto siempre apuntan a memoria válida, y (b) la llamada desde el
//! despachador, que debe garantizar que el procesador tiene las instrucciones. Esa
//! garantía la da `Nucleos`, cuyo nivel solo se construye tras `is_x86_feature_detected!`.
//!
//! Por qué la aritmética por bloque es idéntica a la de ggml (`ggml_vec_dot_q8_0_q8_0`):
//! suma entera exacta de los 32 productos, conversión a f32, y `fmadd(d_w * d_x, suma,
//! acumulador)`. Con VNNI la suma entera es una sola instrucción y da exactamente el
//! mismo entero, carril a carril, que `maddubs + madd` (los productos caben en i16 sin
//! saturar), de modo que AVX2 y AVX-VNNI producen resultados idénticos bit a bit.

#![expect(
    unsafe_code,
    reason = "frontera de los núcleos vectoriales: intrínsecos AVX2/VNNI"
)]

use super::FILAS_GRUPO;
use crate::inferencia::cuantizacion::{
    correccion_bloque, cuantizar_bloque, posicion_escala, ActQ8, BYTES_BLOQUE, Q8_MAXIMO,
    TOKENS_POR_GRUPO, VALORES_BLOQUE,
};
use std::arch::x86_64::*;

/// Carga 32 bytes (cualquier tipo de 1 byte) en un registro de 256 bits.
#[inline]
#[target_feature(enable = "avx")]
fn cargar_32<T>(b: &[T; 32]) -> __m256i {
    const { assert!(std::mem::size_of::<T>() == 1) };
    // SAFETY: `b` es una referencia a 32 elementos de 1 byte (32 bytes válidos y
    // legibles) y `loadu` admite cualquier alineación.
    unsafe { _mm256_loadu_si256(b.as_ptr().cast()) }
}

/// Carga 8 enteros de 32 bits en un registro de 256 bits.
#[inline]
#[target_feature(enable = "avx")]
fn cargar_8_i32(b: &[i32; 8]) -> __m256i {
    // SAFETY: referencia a 8 i32 válidos (32 bytes); `loadu` no exige alineación.
    unsafe { _mm256_loadu_si256(b.as_ptr().cast()) }
}

/// Guarda un registro de 256 bits en 8 enteros de 32 bits.
#[inline]
#[target_feature(enable = "avx")]
fn guardar_8_i32(b: &mut [i32; 8], v: __m256i) {
    // SAFETY: referencia exclusiva a 8 i32 válidos (32 bytes); `storeu` no exige alineación.
    unsafe { _mm256_storeu_si256(b.as_mut_ptr().cast(), v) }
}

/// Carga 8 reales en un registro de 256 bits.
#[inline]
#[target_feature(enable = "avx")]
fn cargar_8(b: &[f32; 8]) -> __m256 {
    // SAFETY: referencia a 8 f32 válidos (32 bytes); `loadu` no exige alineación.
    unsafe { _mm256_loadu_ps(b.as_ptr()) }
}

/// Carga 4 reales en la mitad baja de un registro de 256 bits (la alta a cero).
#[inline]
#[target_feature(enable = "avx")]
fn cargar_4(b: &[f32; 4]) -> __m256 {
    // SAFETY: referencia a 4 f32 válidos (16 bytes); `loadu` no exige alineación.
    _mm256_zextps128_ps256(unsafe { _mm_loadu_ps(b.as_ptr()) })
}

/// Guarda un registro de 256 bits en 8 reales.
#[inline]
#[target_feature(enable = "avx")]
fn guardar_8(b: &mut [f32; 8], v: __m256) {
    // SAFETY: referencia exclusiva a 8 f32 válidos (32 bytes); `storeu` no exige alineación.
    unsafe { _mm256_storeu_ps(b.as_mut_ptr(), v) }
}

/// Suma de los 8 carriles en el orden de `hsum_float_8` de ggml.
#[inline]
#[target_feature(enable = "avx")]
fn suma_horizontal(x: __m256) -> f32 {
    let r = _mm_add_ps(_mm256_extractf128_ps::<1>(x), _mm256_castps256_ps128(x));
    let r = _mm_add_ps(r, _mm_movehl_ps(r, r));
    let r = _mm_add_ss(r, _mm_movehdup_ps(r));
    _mm_cvtss_f32(r)
}

/// Prepara un bloque de pesos para el producto AVX2: su valor absoluto (sin signo), que
/// es el operando sin signo de `maddubs`.
#[inline]
#[target_feature(enable = "avx2")]
fn preparar_avx2(qw: __m256i) -> __m256i {
    _mm256_sign_epi8(qw, qw)
}

/// Suma entera de los 32 productos `w·x` de un bloque en 8 carriles i32 (cuatro productos
/// por carril), con `maddubs` + `madd` (AVX2 puro): `|w|` sin signo por `x` con el signo
/// de `w`. `_corr` no se usa: la corrección solo hace falta cuando los pesos van
/// desplazados.
#[inline]
#[target_feature(enable = "avx2")]
fn suma_avx2(_corr: __m256i, aw: __m256i, x: __m256i, qw: __m256i) -> __m256i {
    _mm256_madd_epi16(
        _mm256_maddubs_epi16(aw, _mm256_sign_epi8(x, qw)),
        _mm256_set1_epi16(1),
    )
}

/// Prepara un bloque de pesos para el producto AVX-VNNI: los desplaza a sin signo
/// (`w + 128`, que en bits es invertir el bit alto).
#[inline]
#[target_feature(enable = "avx2")]
fn preparar_vnni(qw: __m256i) -> __m256i {
    _mm256_xor_si256(qw, _mm256_set1_epi8(i8::MIN))
}

/// Lo mismo con una sola instrucción AVX-VNNI: `corr + Σ (w + 128)·x` por carril es
/// `Σ w·x`, el mismo entero exacto que da la versión con signo, porque `corr` vale
/// `-128 * Σ x` (ver `ActQ8`). Sin el `sign` por pareja, cada pareja fila-token cuesta una
/// instrucción menos.
#[inline]
#[target_feature(enable = "avx2,avxvnni")]
fn suma_vnni(corr: __m256i, wu: __m256i, x: __m256i, _qw: __m256i) -> __m256i {
    _mm256_dpbusd_avx_epi32(corr, wu, x)
}

/// Genera el núcleo «filas de peso × grupos de 4 tokens» para un producto entero concreto.
/// Por qué una macro y no un genérico: `#[target_feature]` no se admite en métodos de
/// traits, y duplicar el cuerpo sería código repetido.
///
/// Por cada pareja (fila, token) la secuencia de operaciones y su orden son EXACTAMENTE los
/// de procesarlas de una en una: suma entera exacta de los 32 productos, conversión a f32 y
/// `fmadd(d_w * d_x, suma, acumulador)` bloque a bloque. Agrupar solo cambia qué se carga
/// una vez y se reutiliza, no la aritmética: el resultado es idéntico bit a bit.
///
/// Tres ahorros por pareja y bloque frente al primer núcleo, todos sin tocar un bit:
/// - la escala del peso viene ya en f32 (se difunde desde memoria en vez de convertir el
///   f16 en cada pasada: eran ~5 instrucciones por fila y bloque);
/// - `d_w * d_x` se calcula de una vez para los cuatro tokens (una multiplicación en lugar
///   de cuatro) y cada pareja solo permuta su carril, en un puerto que el resto no usa;
/// - con VNNI no hay `sign` por pareja (ver [`suma_vnni`]).
macro_rules! nucleo_filas {
    ($nombre:ident, $micro:ident, $caracteristicas:literal, $preparar:ident, $suma:ident) => {
        /// Acumuladores de `R` filas por 4 tokens a lo largo de todos los bloques de `k`.
        #[inline]
        #[target_feature(enable = $caracteristicas)]
        fn $micro<const R: usize>(
            pesos: [&[[u8; BYTES_BLOQUE]]; R],
            escalas_w: [&[f32]; R],
            qs: [&[[i8; VALORES_BLOQUE]]; TOKENS_POR_GRUPO],
            corr: [&[[i32; 8]]; TOKENS_POR_GRUPO],
            escalas_x: &[[f32; TOKENS_POR_GRUPO]],
        ) -> [[__m256; TOKENS_POR_GRUPO]; R] {
            let mut acc = [[_mm256_setzero_ps(); TOKENS_POR_GRUPO]; R];
            let carril: [__m256i; TOKENS_POR_GRUPO] =
                std::array::from_fn(|t| _mm256_set1_epi32(t as i32));
            for b in 0..escalas_x.len() {
                let dx = cargar_4(&escalas_x[b]);
                let mut qw = [_mm256_setzero_si256(); R];
                let mut wp = qw;
                let mut dd = [_mm256_setzero_ps(); R];
                for r in 0..R {
                    let [_, _, q @ ..] = &pesos[r][b];
                    qw[r] = cargar_32(q);
                    wp[r] = $preparar(qw[r]);
                    dd[r] = _mm256_mul_ps(dx, _mm256_set1_ps(escalas_w[r][b]));
                }
                for t in 0..TOKENS_POR_GRUPO {
                    let x = cargar_32(&qs[t][b]);
                    let c = cargar_8_i32(&corr[t][b]);
                    for r in 0..R {
                        let d = _mm256_permutevar8x32_ps(dd[r], carril[t]);
                        let suma = $suma(c, wp[r], x, qw[r]);
                        acc[r][t] = _mm256_fmadd_ps(d, _mm256_cvtepi32_ps(suma), acc[r][t]);
                    }
                }
            }
            acc
        }

        /// `sal[(t - t0) * ld + i]` = fila `i` de `w` (`nfilas` filas Q8_0 contiguas, con
        /// sus escalas `escalas` en f32) por la activación `t`, para `t` en `t0..t1`.
        ///
        /// Los tokens se procesan en los grupos de 4 de `ActQ8`, alineados al 0 global: si
        /// `t0` no es múltiplo de 4 el primer grupo calcula también algún token anterior,
        /// y un último grupo incompleto repite el último token; esos carriles sobrantes se
        /// descartan al guardar.
        #[target_feature(enable = $caracteristicas)]
        pub(super) fn $nombre(
            w: &[u8],
            escalas: &[f32],
            nfilas: usize,
            a: &ActQ8,
            (t0, t1): (usize, usize),
            sal: &mut [f32],
            ld: usize,
        ) {
            let nb = a.nb;
            let ancho = nb * VALORES_BLOQUE;
            let por_fila = nb * BYTES_BLOQUE;
            let fila = |r: usize| {
                w[r * por_fila..(r + 1) * por_fila]
                    .as_chunks::<BYTES_BLOQUE>()
                    .0
            };
            let escala_fila = |r: usize| &escalas[r * nb..(r + 1) * nb];
            for grupo in t0 / TOKENS_POR_GRUPO..t1.div_ceil(TOKENS_POR_GRUPO) {
                let base = grupo * TOKENS_POR_GRUPO;
                let toks: [usize; TOKENS_POR_GRUPO] =
                    std::array::from_fn(|l| (base + l).min(a.n - 1));
                let qs: [&[[i8; VALORES_BLOQUE]]; TOKENS_POR_GRUPO] = toks.map(|t| {
                    a.qs[t * ancho..(t + 1) * ancho]
                        .as_chunks::<VALORES_BLOQUE>()
                        .0
                });
                let corr: [&[[i32; 8]]; TOKENS_POR_GRUPO] =
                    toks.map(|t| a.corr[t * nb * 8..(t + 1) * nb * 8].as_chunks::<8>().0);
                let escalas_x = a.d
                    [grupo * nb * TOKENS_POR_GRUPO..(grupo + 1) * nb * TOKENS_POR_GRUPO]
                    .as_chunks::<TOKENS_POR_GRUPO>()
                    .0;
                // Carriles del grupo que caen dentro de `t0..t1`.
                let validos = t0.max(base) - base..(t1 - base).min(TOKENS_POR_GRUPO);
                let mut r0 = 0;
                while r0 + FILAS_GRUPO <= nfilas {
                    let acc = $micro::<FILAS_GRUPO>(
                        std::array::from_fn(|r| fila(r0 + r)),
                        std::array::from_fn(|r| escala_fila(r0 + r)),
                        qs,
                        corr,
                        escalas_x,
                    );
                    for (r, por_token) in acc.iter().enumerate() {
                        for l in validos.clone() {
                            sal[(base + l - t0) * ld + r0 + r] = suma_horizontal(por_token[l]);
                        }
                    }
                    r0 += FILAS_GRUPO;
                }
                for r in r0..nfilas {
                    let [por_token] = $micro::<1>([fila(r)], [escala_fila(r)], qs, corr, escalas_x);
                    for l in validos.clone() {
                        sal[(base + l - t0) * ld + r] = suma_horizontal(por_token[l]);
                    }
                }
            }
        }
    };
}

nucleo_filas!(
    filas_vnni,
    micro_vnni,
    "avx2,fma,f16c,avxvnni",
    preparar_vnni,
    suma_vnni
);
nucleo_filas!(
    filas_avx2,
    micro_avx2,
    "avx2,fma,f16c",
    preparar_avx2,
    suma_avx2
);

/// Producto escalar f32 con 8 sumas parciales (una por carril) y FMA.
///
/// La reducción final `((p0+p4)+(p1+p5)) + ((p2+p6)+(p3+p7))` NO es la de `hsum` de ggml:
/// es la que tenía el prototipo con el que se midió y verificó la paridad. Cualquier orden
/// es igual de válido (ggml usa otro en su atención, con otro número de acumuladores), pero
/// el vector final es sensible al último bit de cada producto: cambiar el orden mueve el
/// coseno de cada texto en el sexto decimal y el MÍNIMO de la muestra de 300 en el cuarto
/// (0,9991 con este orden, 0,9985 con el de `hsum`), sin que la media cambie. Se conserva
/// este por reproducibilidad frente a las cifras ya publicadas.
#[target_feature(enable = "avx2,fma")]
pub(super) fn punto_f32(a: &[f32], b: &[f32]) -> f32 {
    let (ca, ra) = a.as_chunks::<8>();
    let (cb, rb) = b.as_chunks::<8>();
    let mut acc = _mm256_setzero_ps();
    for (x, y) in ca.iter().zip(cb) {
        acc = _mm256_fmadd_ps(cargar_8(x), cargar_8(y), acc);
    }
    let resto: f32 = ra.iter().zip(rb).map(|(x, y)| x * y).sum();
    let mut p = [0f32; 8];
    guardar_8(&mut p, acc);
    (((p[0] + p[4]) + (p[1] + p[5])) + ((p[2] + p[6]) + (p[3] + p[7]))) + resto
}

/// `acc = red(v * s + acc)` o, sin `v`, `acc = red(acc * s)`; `red` es la ida y vuelta
/// f16 (F16C, redondeo al par) si `emular`. Ocho carriles por iteración y resto escalar.
#[target_feature(enable = "avx2,fma,f16c")]
pub(super) fn mad_f16(acc: &mut [f32], v: Option<&[f32]>, s: f32, emular: bool) {
    let vs = _mm256_set1_ps(s);
    let (ca, ra) = acc.as_chunks_mut::<8>();
    let vacio: &[f32] = &[];
    let (cv, rv) = v.unwrap_or(vacio).as_chunks::<8>();
    for (i, a) in ca.iter_mut().enumerate() {
        let x = cargar_8(a);
        let r = match cv.get(i) {
            Some(vi) => _mm256_fmadd_ps(cargar_8(vi), vs, x),
            None => _mm256_mul_ps(x, vs),
        };
        let r = if emular {
            _mm256_cvtph_ps(_mm256_cvtps_ph::<_MM_FROUND_TO_NEAREST_INT>(r))
        } else {
            r
        };
        guardar_8(a, r);
    }
    for (i, a) in ra.iter_mut().enumerate() {
        let r = match rv.get(i) {
            Some(vi) => vi.mul_add(s, *a),
            None => *a * s,
        };
        *a = if emular {
            crate::inferencia::cuantizacion::redondear_f16(r)
        } else {
            r
        };
    }
}

/// Guarda un registro de 256 bits en 32 enteros de 8 bits.
#[inline]
#[target_feature(enable = "avx")]
fn guardar_32(b: &mut [i8; 32], v: __m256i) {
    // SAFETY: referencia exclusiva a 32 bytes válidos; `storeu` no exige alineación.
    unsafe { _mm256_storeu_si256(b.as_mut_ptr().cast(), v) }
}

/// Redondeo a la rejilla f16 por hardware (F16C, al par más cercano): mismo resultado que
/// `cuantizacion::redondear_f16`, que emula esa instrucción por software.
#[inline]
#[target_feature(enable = "f16c")]
fn redondear_f16_hw(x: f32) -> f32 {
    _mm_cvtss_f32(_mm_cvtph_ps(_mm_cvtps_ph::<_MM_FROUND_TO_NEAREST_INT>(
        _mm_set_ss(x),
    )))
}

/// Cuantiza filas de `k` valores a Q8_0 con la receta exacta de `ActQ8::cuantizar` (`d =
/// redondeo_f16(max|x| / 127)`, `q = redondeo_al_par(x * 127 / max)`) y la disposición de
/// `ActQ8` (`qs`, `d` en grupos de 4 tokens, `corr`), 32 valores por iteración en lugar de
/// uno. Los trozos deben empezar en un grupo de tokens (un múltiplo de 4 filas desde el
/// origen del conjunto).
///
/// Por qué existe: en el prototipo la versión escalar (un `roundevenf` y un cast por valor)
/// se llevaba un 22 % del tiempo de una puntuación del reranker, y además corría en el hilo
/// llamante mientras los demás esperaban. Bit a bit idéntica a la escalar, también con
/// entradas no finitas:
/// - el máximo usa `max_ps(|x|, m)`, que devuelve `m` si `|x|` es NaN, como `f32::max`;
/// - `cvtps2dq` redondea al par más cercano con el MXCSR por defecto, igual que
///   `round_ties_even` para los valores en rango (`|x * id| <= 127,00001` por construcción);
/// - un NaN (o un infinito por cero) se anula ANTES de convertir (el escalar da 0; el
///   hardware daría `i32::MIN`, que `packs` saturaría a -128);
/// - un máximo subnormal, donde `127 / max` desborda, se delega bloque a bloque en la
///   receta escalar.
#[target_feature(enable = "avx2,f16c")]
pub(super) fn cuantizar_filas(x: &[f32], k: usize, qs: &mut [i8], d: &mut [f32], corr: &mut [i32]) {
    let nb = k / VALORES_BLOQUE;
    let abs = _mm256_castsi256_ps(_mm256_set1_epi32(0x7fff_ffff));
    // Reordena las mitades de 128 bits que `packs` deja entrelazadas.
    let orden = _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7);
    let (unos_u8, unos_i16) = (_mm256_set1_epi8(1), _mm256_set1_epi16(1));
    for (t, ((fila, qfila), cfila)) in x
        .chunks_exact(k)
        .zip(qs.chunks_exact_mut(k))
        .zip(corr.chunks_exact_mut(nb * 8))
        .enumerate()
    {
        let bloques = fila
            .as_chunks::<VALORES_BLOQUE>()
            .0
            .iter()
            .zip(qfila.as_chunks_mut::<VALORES_BLOQUE>().0.iter_mut())
            .zip(cfila.as_chunks_mut::<8>().0.iter_mut());
        for (b, ((bx, bq), bc)) in bloques.enumerate() {
            let (trozos, _) = bx.as_chunks::<8>();
            let [a, c, e, g] = [0, 1, 2, 3].map(|i| cargar_8(&trozos[i]));
            let mut m = _mm256_setzero_ps();
            for v in [a, c, e, g] {
                m = _mm256_max_ps(_mm256_and_ps(v, abs), m);
            }
            let r = _mm_max_ps(_mm256_extractf128_ps::<1>(m), _mm256_castps256_ps128(m));
            let r = _mm_max_ps(_mm_movehl_ps(r, r), r);
            let max = _mm_cvtss_f32(_mm_max_ss(_mm_movehdup_ps(r), r));
            let id_escalar = if max != 0.0 { Q8_MAXIMO / max } else { 0.0 };
            let Some(escala) = d.get_mut(posicion_escala(t, b, nb)) else {
                return;
            };
            if !id_escalar.is_finite() {
                // Máximo subnormal: 127 / max desborda y el cast saturante del escalar no lo
                // reproduce el hardware. Es un caso que no ocurre con activaciones reales; se
                // delega en la receta escalar para conservar la identidad bit a bit.
                *escala = cuantizar_bloque(bx, bq);
                *bc = correccion_bloque(bq);
                continue;
            }
            *escala = redondear_f16_hw(max / Q8_MAXIMO);
            let id = _mm256_set1_ps(id_escalar);
            let [qa, qb, qc, qe] = [a, c, e, g].map(|v| {
                let p = _mm256_mul_ps(v, id);
                let ordenado = _mm256_cmp_ps::<_CMP_ORD_Q>(p, p);
                _mm256_cvtps_epi32(_mm256_and_ps(p, ordenado))
            });
            let bytes = _mm256_packs_epi16(_mm256_packs_epi32(qa, qb), _mm256_packs_epi32(qc, qe));
            let q = _mm256_permutevar8x32_epi32(bytes, orden);
            guardar_32(bq, q);
            // Corrección del núcleo VNNI: -128 * (suma de cada 4 valores consecutivos).
            let suma = _mm256_madd_epi16(_mm256_maddubs_epi16(unos_u8, q), unos_i16);
            guardar_8_i32(
                bc,
                _mm256_sub_epi32(_mm256_setzero_si256(), _mm256_slli_epi32::<7>(suma)),
            );
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::inferencia::cuantizacion::{f16_a_f32, redondear_f16};

    /// El redondeo f16 por hardware (que usa la cuantización vectorial) y el de software
    /// (que usa la referencia escalar) deben coincidir en TODO el rango: se recorren los
    /// puntos medios exactos entre f16 consecutivos (los empates, donde cualquier error de
    /// redondeo al par aparece) con sus vecinos inmediatos, más un barrido pseudoaleatorio
    /// de patrones de bits de f32.
    #[test]
    fn redondeo_f16_hardware_igual_que_software() {
        if !(is_x86_feature_detected!("avx2") && is_x86_feature_detected!("f16c")) {
            return;
        }
        let comparar = |x: f32| {
            // SAFETY: f16c comprobado arriba.
            let hw = unsafe { redondear_f16_hw_probado(x) };
            let sw = redondear_f16(x);
            assert!(
                hw.to_bits() == sw.to_bits() || (hw.is_nan() && sw.is_nan()),
                "{x:e} ({:#010x}): hardware {hw:e}, software {sw:e}",
                x.to_bits()
            );
        };
        for h in 0..0x7c00u16 {
            let (a, b) = (f16_a_f32(h), f16_a_f32(h + 1));
            let medio = ((a as f64 + b as f64) / 2.0) as f32;
            for v in [
                medio,
                f32::from_bits(medio.to_bits() - 1),
                f32::from_bits(medio.to_bits() + 1),
            ] {
                comparar(v);
                comparar(-v);
            }
        }
        let mut estado = 0x1234_5678u32;
        for _ in 0..4_000_000 {
            estado = estado.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            comparar(f32::from_bits(estado));
        }
        for x in [
            0.0f32,
            -0.0,
            f32::INFINITY,
            f32::NEG_INFINITY,
            65504.0,
            65519.9,
            65520.0,
        ] {
            comparar(x);
        }
    }

    /// Envoltorio `unsafe` solo para la prueba: llama a la función de hardware con la
    /// característica ya comprobada.
    #[target_feature(enable = "f16c")]
    fn redondear_f16_hw_probado(x: f32) -> f32 {
        redondear_f16_hw(x)
    }
}
