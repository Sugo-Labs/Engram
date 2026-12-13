//! Numérica de bajo nivel independiente del procesador: conversión f16, bloques Q8_0 y
//! activaciones cuantizadas.
//!
//! Q8_0 (ggml): bloques de 32 valores = escala f16 (2 bytes little-endian) + 32 enteros
//! i8, es decir 34 bytes. Igual que llama.cpp en CPU, la activación de cada producto se
//! cuantiza también a Q8_0 y el producto se hace en enteros por bloque, escalado por
//! `d_peso * d_activación` en f32. Replicarlo (y no dequantizar los pesos a f32) es lo
//! que da paridad numérica con llama.cpp y, de paso, velocidad.

/// Bytes de un bloque Q8_0.
pub const BYTES_BLOQUE: usize = 34;
/// Valores que contiene un bloque Q8_0.
pub const VALORES_BLOQUE: usize = 32;

/// f16 (IEEE binario16) a f32, exacto (subnormales incluidos).
pub fn f16_a_f32(h: u16) -> f32 {
    let s = ((h as u32) & 0x8000) << 16;
    let e = ((h >> 10) & 0x1f) as u32;
    let m = (h & 0x3ff) as u32;
    let bits = match (e, m) {
        (0, 0) => s,
        (0, _) => {
            // Subnormal: se desplaza hasta que aparezca el bit implícito.
            let (mut e2, mut m2) = (113u32, m);
            while m2 & 0x400 == 0 {
                m2 <<= 1;
                e2 -= 1;
            }
            s | (e2 << 23) | ((m2 & 0x3ff) << 13)
        }
        (31, _) => s | 0x7f80_0000 | (m << 13),
        _ => s | ((e + 112) << 23) | (m << 13),
    };
    f32::from_bits(bits)
}

/// f32 a f16 con redondeo al par más cercano: lo mismo que hace F16C (`vcvtps2ph`),
/// que es la conversión de ggml en x86. Satura a infinito y conserva NaN.
pub fn f32_a_f16(x: f32) -> u16 {
    let b = x.to_bits();
    let s = ((b >> 16) & 0x8000) as u16;
    let e = ((b >> 23) & 0xff) as i32;
    let m = b & 0x7f_ffff;
    if e == 255 {
        return s | 0x7c00 | if m != 0 { 0x200 } else { 0 };
    }
    let e16 = e - 112;
    if e16 >= 31 {
        return s | 0x7c00;
    }
    let (h, resto, mitad) = if e16 <= 0 {
        if e16 < -10 {
            return s;
        }
        let mm = m | 0x80_0000;
        let d = (14 - e16) as u32;
        (mm >> d, mm & ((1 << d) - 1), 1u32 << (d - 1))
    } else {
        (((e16 as u32) << 10) | (m >> 13), m & 0x1fff, 0x1000)
    };
    // El acarreo puede subir al exponente (o a infinito): es el comportamiento correcto.
    let h = if resto > mitad || (resto == mitad && h & 1 == 1) {
        h + 1
    } else {
        h
    };
    s | h as u16
}

/// Redondea un f32 a la rejilla f16 (emula la caché KV en F16 de llama.cpp).
///
/// La gráfica lo hace con `cvt.rn.f16.f32` y vuelta (`inferencia/gpu/ptx/comun.rs`), que debe dar
/// estos mismos bits en todo valor no NaN; lo vigila la prueba de las 2^32 entradas de la gráfica.
pub fn redondear_f16(x: f32) -> f32 {
    f16_a_f32(f32_a_f16(x))
}

/// Tokens cuyas escalas se guardan juntas (ver [`ActQ8`]): el grupo que procesa a la vez el
/// núcleo vectorial.
pub const TOKENS_POR_GRUPO: usize = 4;

/// Activaciones de `n` filas de `k` valores cuantizadas a Q8_0 con la receta de la ruta
/// AVX2 de ggml (`d = max|x| / 127` guardado en f16; `q` = redondeo al par de
/// `x * (127 / max)`).
///
/// Los datos se guardan en el formato que más le conviene al núcleo del producto, no al
/// de ggml:
/// - `qs`: enteros token-mayor (32 bytes contiguos por bloque).
/// - `d`: escalas ya en f32, en grupos de [`TOKENS_POR_GRUPO`] tokens y bloque a bloque
///   (`d[(t / 4) * nb * 4 + b * 4 + t % 4]`): las cuatro escalas de un bloque para los
///   cuatro tokens del grupo son contiguas y salen en una sola carga. Los tokens que
///   faltan para completar el último grupo quedan a cero.
/// - `corr`: por token y bloque, ocho enteros `-128 * (suma de 4 valores consecutivos)`.
///   El núcleo AVX-VNNI multiplica sin signo × con signo, así que desplaza los pesos a
///   `w + 128` (sin signo) y arranca el acumulador con esta corrección: el entero que
///   resulta es EXACTAMENTE `Σ w·x` de cada carril, el mismo que da el producto con signo.
///   Se calcula una vez al cuantizar y se reutiliza para todas las filas de peso.
pub struct ActQ8 {
    /// Número de filas (tokens).
    pub n: usize,
    /// Bloques Q8_0 por fila (`k / 32`).
    pub nb: usize,
    pub(crate) qs: Vec<i8>,
    pub(crate) d: Vec<f32>,
    pub(crate) corr: Vec<i32>,
}

impl ActQ8 {
    /// Longitudes de `(qs, d, corr)` para `n` filas de `nb` bloques.
    pub(crate) fn longitudes(n: usize, nb: usize) -> (usize, usize, usize) {
        (
            n * nb * VALORES_BLOQUE,
            n.div_ceil(TOKENS_POR_GRUPO) * TOKENS_POR_GRUPO * nb,
            n * nb * 8,
        )
    }

    /// Activaciones a cero para `n` filas de `nb` bloques, listas para rellenar.
    pub(crate) fn vacia(n: usize, nb: usize) -> ActQ8 {
        let (lq, ld, lc) = ActQ8::longitudes(n, nb);
        ActQ8 {
            n,
            nb,
            qs: vec![0; lq],
            d: vec![0.0; ld],
            corr: vec![0; lc],
        }
    }

    /// Escala del bloque `b` del token `t`.
    pub(crate) fn escala(&self, t: usize, b: usize) -> f32 {
        self.d[(t / TOKENS_POR_GRUPO) * self.nb * TOKENS_POR_GRUPO
            + b * TOKENS_POR_GRUPO
            + t % TOKENS_POR_GRUPO]
    }

    /// ¿Los búferes tienen el tamaño que exige el núcleo para `n` filas y `nb` bloques?
    pub(crate) fn coherente(&self) -> bool {
        (self.qs.len(), self.d.len(), self.corr.len()) == ActQ8::longitudes(self.n, self.nb)
    }

    /// Cuantiza `x` (filas contiguas de `k` valores; `k` múltiplo de 32). Es la referencia
    /// escalar: [`crate::inferencia::nucleos::Nucleos::cuantizar`] da lo mismo, bit a bit,
    /// con instrucciones vectoriales.
    pub fn cuantizar(x: &[f32], k: usize) -> ActQ8 {
        let n = x.len().checked_div(k).unwrap_or(0);
        let mut a = ActQ8::vacia(n, k / VALORES_BLOQUE);
        cuantizar_escalar(x, k, &mut a.qs, &mut a.d, &mut a.corr);
        a
    }
}

/// Posición de la escala del bloque `b` del token `t` DENTRO de un trozo de `d` que
/// empieza en un grupo de tokens (`t` relativo al trozo).
#[inline]
pub(crate) fn posicion_escala(t: usize, b: usize, nb: usize) -> usize {
    (t / TOKENS_POR_GRUPO) * nb * TOKENS_POR_GRUPO + b * TOKENS_POR_GRUPO + t % TOKENS_POR_GRUPO
}

/// Cuantiza filas de `k` valores (referencia escalar) sobre `qs`, `d` y `corr` con la
/// disposición de [`ActQ8`]. Los trozos deben empezar en un grupo de tokens y encajar
/// con las filas de `x`; lo que sobre se ignora.
pub(crate) fn cuantizar_escalar(
    x: &[f32],
    k: usize,
    qs: &mut [i8],
    d: &mut [f32],
    corr: &mut [i32],
) {
    let nb = k / VALORES_BLOQUE;
    if nb == 0 {
        return;
    }
    for (t, fila) in x.chunks_exact(k).enumerate() {
        for (b, bx) in fila.as_chunks::<VALORES_BLOQUE>().0.iter().enumerate() {
            let inicio = (t * nb + b) * VALORES_BLOQUE;
            let Some(bq) = qs
                .get_mut(inicio..inicio + VALORES_BLOQUE)
                .and_then(|s| s.first_chunk_mut::<VALORES_BLOQUE>())
            else {
                return;
            };
            let escala = cuantizar_bloque(bx, bq);
            if let Some(e) = d.get_mut(posicion_escala(t, b, nb)) {
                *e = escala;
            }
            if let Some(c) = corr
                .get_mut((t * nb + b) * 8..(t * nb + b) * 8 + 8)
                .and_then(|s| s.first_chunk_mut::<8>())
            {
                *c = correccion_bloque(bq);
            }
        }
    }
}

/// Corrección de un bloque ya cuantizado: por carril de 4 valores consecutivos,
/// `-128 * suma` (ver [`ActQ8`]). Cabe de sobra en un i32: |suma| <= 508.
pub(crate) fn correccion_bloque(bq: &[i8; VALORES_BLOQUE]) -> [i32; 8] {
    std::array::from_fn(|l| {
        -128 * bq[4 * l..4 * l + 4]
            .iter()
            .map(|q| i32::from(*q))
            .sum::<i32>()
    })
}

/// Mayor entero de un bloque Q8_0: la escala es `max|x| / Q8_MAXIMO` y el factor de
/// cuantización `Q8_MAXIMO / max|x|`. Con nombre porque lo comparten la receta escalar, el núcleo
/// vectorial (`x86::cuantizar_filas`) y la réplica de la gráfica (`gpu/ptx/cuantizar.rs`).
pub(crate) const Q8_MAXIMO: f32 = 127.0;

/// Cuantiza UN bloque de 32 reales y devuelve su escala (ya redondeada a f16): la receta de
/// ggml en un solo sitio, que usan tanto [`ActQ8::cuantizar`] como el núcleo vectorial para
/// los bloques donde su aritmética no sería idéntica (ver `x86::cuantizar_filas`).
///
/// La gráfica la replica operación a operación (`gpu/ptx/comun.rs`, que usan el núcleo de
/// cuantizar y el epílogo E1 del producto); cambiarla exige que las pruebas bit a bit de la
/// gráfica sigan verdes.
pub(crate) fn cuantizar_bloque(bx: &[f32; VALORES_BLOQUE], bq: &mut [i8; VALORES_BLOQUE]) -> f32 {
    let max = bx.iter().fold(0f32, |m, v| m.max(v.abs()));
    let id = if max != 0.0 { Q8_MAXIMO / max } else { 0.0 };
    for (q, v) in bq.iter_mut().zip(bx) {
        // |v * id| <= 127 por construcción, salvo con máximos subnormales: ahí `id`
        // desborda a infinito y el resultado es el del cast saturante de Rust, que el
        // hardware no reproduce.
        *q = (v * id).round_ties_even() as i32 as i8;
    }
    redondear_f16(max / Q8_MAXIMO)
}

/// Dequantiza una fila Q8_0 a f32 (lectura de una fila de la tabla de embeddings).
pub fn dequantizar_q8(fila: &[u8], sal: &mut [f32]) {
    for (bs, bx) in fila
        .as_chunks::<BYTES_BLOQUE>()
        .0
        .iter()
        .zip(sal.as_chunks_mut::<VALORES_BLOQUE>().0.iter_mut())
    {
        let d = f16_a_f32(u16::from_le_bytes([bs[0], bs[1]]));
        for (v, q) in bx.iter_mut().zip(&bs[2..]) {
            *v = d * (*q as i8) as f32;
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn f16_ida_y_vuelta() {
        for &x in &[0.0f32, 1.0, -2.5, 65504.0, 6.1e-5, 5.96e-8, 1e-3, 0.1] {
            let r = redondear_f16(x);
            assert!((r - x).abs() <= x.abs() * 1e-3 + 6e-8, "{x} -> {r}");
        }
        assert_eq!(f32_a_f16(1.0), 0x3c00);
        assert_eq!(f32_a_f16(65520.0), 0x7c00); // redondea a infinito
        assert_eq!(f16_a_f32(0x0001), 5.960_464_5e-8);
    }

    #[test]
    fn f16_toda_la_rejilla_es_punto_fijo() {
        // Toda la rejilla f16 finita debe sobrevivir a la ida y vuelta: si el redondeo
        // fallara en un solo valor representable, la emulación de la caché KV mentiría.
        for h in 0..=u16::MAX {
            let x = f16_a_f32(h);
            if x.is_finite() {
                let vuelta = f32_a_f16(x);
                // +0 y -0 son valores distintos pero ambos puntos fijos.
                assert_eq!(vuelta, h, "{h:#06x} -> {x}");
            }
        }
    }

    #[test]
    fn cuantizar_reconstruye_con_error_de_medio_paso() {
        let x: Vec<f32> = (0..64).map(|i| (i as f32 - 31.5) * 0.37).collect();
        let a = ActQ8::cuantizar(&x, 64);
        assert_eq!((a.n, a.nb), (1, 2));
        for (b, bloque) in x.as_chunks::<VALORES_BLOQUE>().0.iter().enumerate() {
            for (j, v) in bloque.iter().enumerate() {
                let rec = a.qs[b * VALORES_BLOQUE + j] as f32 * a.escala(0, b);
                assert!(
                    (rec - v).abs() <= a.escala(0, b) * 0.51 + 1e-6,
                    "{v} vs {rec}"
                );
            }
        }
    }

    #[test]
    fn dequantizar_una_fila() {
        let mut bloque = vec![0u8; BYTES_BLOQUE];
        bloque[..2].copy_from_slice(&f32_a_f16(0.5).to_le_bytes());
        bloque[2] = 4;
        bloque[3] = (-2i8) as u8;
        let mut sal = vec![0f32; VALORES_BLOQUE];
        dequantizar_q8(&bloque, &mut sal);
        assert_eq!((sal[0], sal[1], sal[2]), (2.0, -1.0, 0.0));
    }
}
