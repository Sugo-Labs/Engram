//! Operaciones elementales de los modelos (RMSNorm y SiLU de los tipo llama; LayerNorm y
//! GELU de los tipo BERT). La numérica sigue la de ggml para conservar la paridad con
//! llama.cpp.

use crate::inferencia::cuantizacion::{f16_a_f32, f32_a_f16, redondear_f16};
use crate::inferencia::matematicas::{exp_f32, tanh_f32};
use std::sync::OnceLock;

/// RMSNorm de cada fila de `x` (ancho = `peso.len()`) multiplicada por `peso`, como ggml:
/// suma de cuadrados en f64, escala `1 / sqrt(media + eps)` en f32 y luego el producto
/// por el peso. La suma en f64 no es capricho: con anchos de 1024 y activaciones de
/// magnitud muy desigual la suma en f32 cambia el último bit de la escala, y ese bit
/// se amplifica a lo largo de 28 capas.
pub fn rms_norm(x: &mut [f32], peso: &[f32], eps: f32) {
    let d = peso.len();
    if d == 0 {
        return;
    }
    for fila in x.chunks_exact_mut(d) {
        let suma: f64 = fila.iter().map(|v| (v * v) as f64).sum();
        let media = (suma / d as f64) as f32;
        let escala = 1.0 / (media + eps).sqrt();
        for (v, w) in fila.iter_mut().zip(peso) {
            *v = (*v * escala) * w;
        }
    }
}

/// SiLU(g) · u, el SwiGLU de la red de avance (`ggml_swiglu`).
///
/// Usa `exp_f32` propia, no la de `std`: la `libm` de cada sistema redondea distinto en el
/// último bit y esa diferencia se amplificaba capa a capa hasta dar vectores distintos en
/// Windows y Linux (decisión D-43 de `MIGRACION.md`).
#[inline]
pub fn silu_por(g: f32, u: f32) -> f32 {
    g / (1.0 + exp_f32(-g)) * u
}

/// Valor con que arrancan las sumas en f64 de [`layer_norm`]. `-0` es el neutro exacto de la
/// suma IEEE (`-0 + x == x` para todo `x`, `+0` incluido) y el que usa `Iterator::sum` de `std`,
/// que era lo que hacía antes esta función: con nombre, el signo de la media de una fila toda de
/// `-0` no depende de la versión de `std`, y la gráfica (`gpu/ptx/norma.rs`) arranca igual.
pub(crate) const SUMA_INICIAL: f64 = -0.0;

/// LayerNorm de cada fila de `x` (ancho = `peso.len()`): `((x - media) * escala) * peso +
/// sesgo`, con las mismas operaciones y el mismo orden que `ggml_norm` seguido de `mul` y
/// `add`. Como en ggml, la media se redondea a f32 antes de restarla y la varianza es la
/// media de los cuadrados de las diferencias (no la fórmula `E[x²] - E[x]²`, que pierde
/// precisión con activaciones de media grande). Las sumas van en f64, en orden, por la misma
/// razón que en [`rms_norm`].
///
/// La gráfica la replica operación a operación (`gpu/ptx/norma.rs`); cambiarla exige que la
/// prueba bit a bit de la gráfica siga verde.
pub fn layer_norm(x: &mut [f32], peso: &[f32], sesgo: &[f32], eps: f32) {
    let d = peso.len();
    if d == 0 || sesgo.len() != d {
        return;
    }
    for fila in x.chunks_exact_mut(d) {
        let suma = fila.iter().fold(SUMA_INICIAL, |s, v| s + f64::from(*v));
        let media = (suma as f32) / d as f32;
        // Los cuadrados nunca son `-0`: arrancar en `+0` o en `-0` da lo mismo.
        let mut cuadrados = SUMA_INICIAL;
        for v in fila.iter_mut() {
            *v -= media;
            cuadrados += (*v * *v) as f64;
        }
        let varianza = (cuadrados / d as f64) as f32;
        let escala = 1.0 / (varianza + eps).sqrt();
        for ((v, w), b) in fila.iter_mut().zip(peso).zip(sesgo) {
            *v = (*v * escala) * w + b;
        }
    }
}

/// «Suma y norma» de las capas de BERT: suma el residuo (si lo hay) a `x` valor a valor en f32
/// y aplica [`layer_norm`] a cada fila. `residuo` se alinea con `x` desde su principio; si es
/// más corto, solo se suma lo que cubre.
///
/// Vive aquí, y no en el reranker, porque es la receta entera que replica la gráfica
/// (`gpu/ptx/norma.rs`, núcleo `residuo_norma`): un solo dueño para las dos vías.
pub(crate) fn residuo_y_layer_norm(
    x: &mut [f32],
    residuo: Option<&[f32]>,
    peso: &[f32],
    sesgo: &[f32],
    eps: f32,
) {
    if let Some(r) = residuo {
        for (a, b) in x.iter_mut().zip(r) {
            *a += b;
        }
    }
    layer_norm(x, peso, sesgo, eps);
}

/// Tabla de GELU de ggml: `GELU` (aproximación con `tanh`) evaluada sobre CADA valor f16 y
/// redondeada a f16. ggml-cpu no calcula la GELU en f32: convierte la entrada a f16 y
/// consulta esta tabla de 65 536 entradas (`ggml_table_gelu_f16`). Reproducirlo, y no la
/// GELU exacta, es lo que acerca las puntuaciones a las de llama.cpp: el redondeo a f16
/// de cada activación de la red de avance es del orden de 1e-3 relativo y se acumula
/// capa a capa. Se guarda ya en f32 para no reconvertir en el bucle interno. La `tanh` es la
/// propia (`tanh_f32`): con la de `std` la tabla difería entre sistemas en el 9,7 % de las
/// entradas (medido con `examples/sonda_libm.rs`, decisión D-43).
///
/// `pub(crate)` porque la gráfica no la recalcula: sube ESTA tabla (`gpu/tablas.rs`) y la consulta
/// con el mismo índice, de modo que solo existe una.
pub(crate) fn tabla_gelu() -> &'static [f32] {
    static TABLA: OnceLock<Vec<f32>> = OnceLock::new();
    TABLA.get_or_init(|| {
        const SQRT_2_SOBRE_PI: f32 = 0.797_884_6;
        const COEF_A: f32 = 0.044_715;
        (0..=u16::MAX)
            .map(|h| {
                let x = f16_a_f32(h);
                redondear_f16(
                    0.5 * x * (1.0 + tanh_f32(SQRT_2_SOBRE_PI * x * (1.0 + COEF_A * x * x))),
                )
            })
            .collect()
    })
}

/// Hasta aquí (incluido) [`gelu`] da `0` sin consultar la tabla, como ggml.
pub(crate) const GELU_CERO_HASTA: f32 = -10.0;
/// Desde aquí [`gelu`] devuelve la entrada sin consultar la tabla, como ggml.
pub(crate) const GELU_IDENTIDAD_DESDE: f32 = 10.0;

/// GELU como la calcula ggml en CPU (`ggml_vec_gelu_f32` con `GGML_GELU_FP16`): cero por
/// debajo de -10, identidad por encima de 10 y, entre medias, la tabla indexada por el f16
/// de la entrada.
///
/// La gráfica la replica en `inferencia/gpu/ptx/comun.rs` con los umbrales y la tabla de aquí;
/// cambiarla exige que la prueba bit a bit de la gráfica siga verde.
#[inline]
pub fn gelu(x: f32) -> f32 {
    if x <= GELU_CERO_HASTA {
        0.0
    } else if x >= GELU_IDENTIDAD_DESDE {
        x
    } else {
        // La tabla tiene 65 536 entradas y el índice es un u16: no puede salirse.
        tabla_gelu()
            .get(f32_a_f16(x) as usize)
            .copied()
            .unwrap_or(f32::NAN)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn rms_norm_normaliza_cada_fila() {
        let mut x = vec![3.0f32, 4.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        rms_norm(&mut x, &[1.0; 4], 0.0);
        let rms = |f: &[f32]| (f.iter().map(|v| v * v).sum::<f32>() / 4.0).sqrt();
        assert!((rms(&x[..4]) - 1.0).abs() < 1e-6 && (rms(&x[4..]) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn layer_norm_deja_media_cero_y_varianza_uno() {
        let mut x = vec![1.0f32, 2.0, 3.0, 4.0, 10.0, 10.0, 10.0, 14.0];
        layer_norm(&mut x, &[1.0; 4], &[0.0; 4], 0.0);
        for fila in x.chunks(4) {
            let m: f32 = fila.iter().sum::<f32>() / 4.0;
            let v: f32 = fila.iter().map(|a| (a - m) * (a - m)).sum::<f32>() / 4.0;
            assert!(m.abs() < 1e-6 && (v - 1.0).abs() < 1e-5, "{m} {v}");
        }
    }

    #[test]
    fn layer_norm_aplica_peso_y_sesgo() {
        let mut x = vec![-1.0f32, 1.0];
        layer_norm(&mut x, &[2.0, 3.0], &[0.5, -0.5], 0.0);
        assert!((x[0] - (-1.5)).abs() < 1e-6 && (x[1] - 2.5).abs() < 1e-6);
    }

    #[test]
    fn gelu_en_puntos_conocidos_y_extremos() {
        assert_eq!(gelu(0.0), 0.0);
        assert_eq!(gelu(-20.0), 0.0);
        assert_eq!(gelu(12.5), 12.5);
        // GELU(1) = 0,8412 (aproximación tanh); el redondeo a f16 cabe en 1e-3.
        assert!((gelu(1.0) - 0.841_192).abs() < 1e-3);
        assert!((gelu(-1.0) - (-0.158_808)).abs() < 1e-3);
        assert!(gelu(f32::NAN).is_nan());
    }

    #[test]
    fn silu_en_puntos_conocidos() {
        assert_eq!(silu_por(0.0, 5.0), 0.0);
        assert!((silu_por(1.0, 1.0) - 0.731_058_6).abs() < 1e-6);
    }
}
