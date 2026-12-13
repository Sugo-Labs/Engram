//! Velocidad de las funciones matemáticas propias frente a las de `std` (la `libm` del sistema).
//!
//! Uso: `cargo run --release --example medida_matematicas [pasadas]`. Cada función se mide sobre
//! un vector fijo de entradas del rango REAL de la red (argumentos del softmax de la atención y de
//! SiLU, ángulos de RoPE, entradas de la GELU) y se imprime el MÍNIMO de las pasadas en
//! nanosegundos por llamada: con otros trabajos compilando en la máquina el ruido solo suma
//! tiempo, así que el menor de varias pasadas es la mejor estimación del coste real.
//!
//! Aquí se llama a `std` a propósito (es la referencia de velocidad), de ahí el `allow`.

#![expect(
    clippy::disallowed_methods,
    reason = "se llama a la función de `std` a propósito: es la referencia contra la que se mide la propia (D-43)"
)]

use engram_motor::inferencia::matematicas::{
    cos_f32, exp_f32, exp_f64, potencia_f32, seno_coseno_f32, sin_f32, tanh_f32,
};
use std::hint::black_box;
use std::time::Instant;

/// Entradas por pasada.
const N: usize = 1 << 20;

/// Generador congruencial: entradas deterministas sin dependencias.
fn siguiente(estado: &mut u64) -> u64 {
    *estado = estado
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *estado >> 11
}

/// `n` reales al azar en `[a, b)`.
fn entradas(n: usize, a: f32, b: f32) -> Vec<f32> {
    let mut e = 0x1234_5678_9abc_def0u64;
    (0..n)
        .map(|_| a + (siguiente(&mut e) as f32 / (1u64 << 53) as f32) * (b - a))
        .collect()
}

/// Mínimo de `pasadas` en ns por llamada de `f` aplicada a todas las entradas.
fn minimo(pasadas: usize, x: &[f32], f: impl Fn(f32) -> f32) -> f64 {
    let mut mejor = f64::INFINITY;
    for _ in 0..pasadas {
        let t = Instant::now();
        let mut acc = 0f32;
        for &v in x {
            acc += f(black_box(v));
        }
        black_box(acc);
        mejor = mejor.min(t.elapsed().as_secs_f64() * 1e9 / x.len() as f64);
    }
    mejor
}

fn fila(nombre: &str, propia: f64, sistema: f64) {
    println!(
        "{nombre:<28} propia {propia:6.2} ns   std {sistema:6.2} ns   cociente {:.2}",
        propia / sistema
    );
}

fn main() {
    let pasadas: usize = std::env::args()
        .nth(1)
        .and_then(|p| p.parse().ok())
        .unwrap_or(8);
    // Softmax de la atención y SiLU: argumentos negativos moderados.
    let neg = entradas(N, -20.0, 0.0);
    let simetricas = entradas(N, -12.0, 12.0);
    let angulos = entradas(N, 0.0, 4096.0);
    fila(
        "exp_f32 (-20..0)",
        minimo(pasadas, &neg, exp_f32),
        minimo(pasadas, &neg, f32::exp),
    );
    fila(
        "exp_f32 (-12..12)",
        minimo(pasadas, &simetricas, exp_f32),
        minimo(pasadas, &simetricas, f32::exp),
    );
    fila(
        "tanh_f32 (-12..12)",
        minimo(pasadas, &simetricas, tanh_f32),
        minimo(pasadas, &simetricas, f32::tanh),
    );
    fila(
        "sin_f32 (0..4096)",
        minimo(pasadas, &angulos, sin_f32),
        minimo(pasadas, &angulos, f32::sin),
    );
    fila(
        "cos_f32 (0..4096)",
        minimo(pasadas, &angulos, cos_f32),
        minimo(pasadas, &angulos, f32::cos),
    );
    fila(
        "seno+coseno (0..4096)",
        minimo(pasadas, &angulos, |x| {
            let (s, c) = seno_coseno_f32(x);
            s + c
        }),
        minimo(pasadas, &angulos, |x| x.sin() + x.cos()),
    );
    let bases = entradas(N, 1.0, 1.0e6);
    fila(
        "potencia_f32 (1..1e6, -1/64)",
        minimo(pasadas, &bases, |x| potencia_f32(x, -0.015_625)),
        minimo(pasadas, &bases, |x| x.powf(-0.015_625)),
    );
    // `exp` de f64 (sigmoide final del reranker).
    let mut mejor_p = f64::INFINITY;
    let mut mejor_s = f64::INFINITY;
    for _ in 0..pasadas {
        let t = Instant::now();
        let mut acc = 0f64;
        for &v in &neg {
            acc += exp_f64(black_box(f64::from(v)));
        }
        black_box(acc);
        mejor_p = mejor_p.min(t.elapsed().as_secs_f64() * 1e9 / N as f64);
        let t = Instant::now();
        let mut acc = 0f64;
        for &v in &neg {
            acc += black_box(f64::from(v)).exp();
        }
        black_box(acc);
        mejor_s = mejor_s.min(t.elapsed().as_secs_f64() * 1e9 / N as f64);
    }
    fila("exp_f64 (-20..0)", mejor_p, mejor_s);
}
