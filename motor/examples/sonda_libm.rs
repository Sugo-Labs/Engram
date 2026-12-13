//! Sonda de la biblioteca matemática del sistema: vuelca los pares (entrada, salida) de
//! las funciones transcendentes que usa la inferencia, para compararlos entre sistemas.
//!
//! Por qué existe: la inferencia usaba `+ - * /` y `sqrt`, que el estándar IEEE 754 fija
//! al bit, MÁS `exp`, `tanh`, `powf`, `sin` y `cos` de `std`, que delegan en la `libm` del
//! sistema (UCRT en Windows, glibc en Linux, la de Apple en macOS) y que NO están
//! obligadas a devolver el mismo último bit. Si la huella bit a bit de una puntuación
//! difiere entre dos sistemas con el mismo binario lógico, esta sonda dice cuál de esas
//! funciones es la culpable y en cuántas entradas.
//!
//! Uso: `cargo run --release --example sonda_libm -- <carpeta-de-salida>` en cada sistema y
//! comparar los ficheros `<función>.bin` (pares `u32 entrada, u32 salida`, o `u64` para las
//! de f64, en little endian). Las entradas son las REALES de la red: la tabla de GELU
//! (todos los f16), el rotatorio de posiciones (RoPE), los argumentos del softmax y de SiLU
//! y los logits de la sigmoide final; más una malla densa. Sin datos personales.
//!
//! Desde la decisión D-43 la red ya NO llama a esas funciones (usa `inferencia::matematicas`,
//! que da los mismos bits en todo sistema): la sonda se conserva como instrumento de
//! diagnóstico y como prueba de que el problema existe, y por eso es el único sitio que aún
//! las llama de `std` a propósito.

#![expect(
    clippy::disallowed_methods,
    reason = "se llama a la función de `std` a propósito: es la referencia contra la que se mide la propia (D-43)"
)]

use engram_motor::inferencia::cuantizacion::f16_a_f32;
use std::io::Write;

/// Generador congruencial: entradas deterministas sin dependencias.
fn siguiente(estado: &mut u64) -> u64 {
    *estado = estado
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *estado >> 11
}

/// Real al azar en `[a, b)`.
fn azar(estado: &mut u64, a: f32, b: f32) -> f32 {
    a + (siguiente(estado) as f32 / (1u64 << 53) as f32) * (b - a)
}

fn volcar_f32(dir: &str, nombre: &str, entradas: &[f32], f: impl Fn(f32) -> f32) {
    let mut fichero = Vec::with_capacity(entradas.len() * 8);
    let mut huella = 0xcbf2_9ce4_8422_2325u64;
    for &x in entradas {
        let y = f(x);
        for b in x
            .to_bits()
            .to_le_bytes()
            .into_iter()
            .chain(y.to_bits().to_le_bytes())
        {
            fichero.push(b);
            huella = (huella ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    escribir(dir, nombre, &fichero);
    println!(
        "{nombre:<14} {:>8} entradas  huella={huella:016x}",
        entradas.len()
    );
}

fn volcar_f64(dir: &str, nombre: &str, entradas: &[f64], f: impl Fn(f64) -> f64) {
    let mut fichero = Vec::with_capacity(entradas.len() * 16);
    let mut huella = 0xcbf2_9ce4_8422_2325u64;
    for &x in entradas {
        let y = f(x);
        for b in x
            .to_bits()
            .to_le_bytes()
            .into_iter()
            .chain(y.to_bits().to_le_bytes())
        {
            fichero.push(b);
            huella = (huella ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    escribir(dir, nombre, &fichero);
    println!(
        "{nombre:<14} {:>8} entradas  huella={huella:016x}",
        entradas.len()
    );
}

fn escribir(dir: &str, nombre: &str, bytes: &[u8]) {
    if let Ok(mut f) = std::fs::File::create(format!("{dir}/{nombre}.bin")) {
        let _ = f.write_all(bytes);
    }
}

fn main() -> Result<(), String> {
    let dir = std::env::args()
        .nth(1)
        .ok_or("falta la carpeta de salida")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut e = 0x2545_f491_4f6c_dd1du64;

    // exp f32: argumentos del softmax en línea (`m - s`, siempre <= 0) y de SiLU (`-g`).
    let exp32: Vec<f32> = (0..400_000)
        .map(|i| {
            if i % 2 == 0 {
                azar(&mut e, -30.0, 0.0)
            } else {
                azar(&mut e, -30.0, 30.0)
            }
        })
        .collect();
    volcar_f32(&dir, "exp_f32", &exp32, f32::exp);

    // tanh f32: los argumentos reales de la tabla de GELU (los 65 536 f16) y del cabezal.
    let mut tanh32: Vec<f32> = (0..=u16::MAX)
        .map(|h| {
            let x = f16_a_f32(h);
            0.797_884_6 * x * (1.0 + 0.044_715 * x * x)
        })
        .filter(|a| a.is_finite())
        .collect();
    tanh32.extend((0..200_000).map(|_| azar(&mut e, -6.0, 6.0)));
    volcar_f32(&dir, "tanh_f32", &tanh32, f32::tanh);

    // powf y RoPE: el paso `base^(-2/d)` y las thetas acumuladas por producto, como la tabla
    // de posiciones de la red.
    let mut bases = Vec::new();
    for base in [10_000.0f32, 500_000.0, 1_000_000.0] {
        for d in [64.0f32, 128.0] {
            bases.push((base, -2.0 / d));
        }
    }
    let (mut cos_in, mut sin_in) = (Vec::new(), Vec::new());
    for (base, exponente) in &bases {
        let paso = base.powf(*exponente);
        for p in 0..1024u32 {
            let mut theta = p as f32;
            for _ in 0..64 {
                cos_in.push(theta);
                sin_in.push(theta);
                theta *= paso;
            }
        }
    }
    // powf: pocas entradas (una por modelo y ancho de cabeza), se imprimen enteras.
    for (i, (base, exponente)) in bases.iter().enumerate() {
        let r = base.powf(*exponente);
        println!(
            "powf({base}, {exponente}) = {:08x}  (caso {i})",
            r.to_bits()
        );
    }
    volcar_f32(&dir, "cos_f32", &cos_in, f32::cos);
    volcar_f32(&dir, "sin_f32", &sin_in, f32::sin);

    // exp f64: la sigmoide final del reranker, sobre logits de f32 convertidos a f64.
    let exp64: Vec<f64> = (0..200_000)
        .map(|_| -f64::from(azar(&mut e, -40.0, 40.0)))
        .collect();
    volcar_f64(&dir, "exp_f64", &exp64, f64::exp);
    Ok(())
}
