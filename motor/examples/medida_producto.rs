//! Banco del producto matriz × activaciones (el núcleo de toda la inferencia): GMAC/s por
//! hilos y techo de instrucciones, con pesos y activaciones sintéticos y la huella de la
//! salida para comprobar que no cambia entre versiones.
//!
//! Uso: `cargo run --release --example medida_producto -- [hilos[,hilos]] [tokens] [k] [filas] [escalar|avx2|auto]`
//! (por defecto `1,14 200 1024 4096 auto`). Cada medida es el MÍNIMO de varias pasadas, que
//! es la estimación fiable cuando hay otros procesos compitiendo.

#[path = "comun/mod.rs"]
mod comun;

use comun::huella;
use engram_motor::inferencia::cuantizacion::{f32_a_f16, BYTES_BLOQUE, VALORES_BLOQUE};
use engram_motor::inferencia::hilos::con_cuadrilla;
use engram_motor::inferencia::matriz::{matmul, Fusion, MatQ8};
use engram_motor::inferencia::nucleos::{Nucleos, Tope};
use std::sync::Arc;
use std::time::Instant;

/// Generador congruencial: pesos y activaciones deterministas sin dependencias.
fn siguiente(estado: &mut u32) -> u32 {
    *estado = estado.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    *estado >> 8
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let hilos_lista = args.get(1).map(String::as_str).unwrap_or("1,14");
    let parse =
        |i: usize, defecto: usize| args.get(i).and_then(|v| v.parse().ok()).unwrap_or(defecto);
    let (n, k, filas) = (parse(2, 200), parse(3, 1024), parse(4, 4096));
    let tope = match args.get(5).map(String::as_str) {
        Some("escalar") => Tope::Escalar,
        Some("avx2") => Tope::Avx2,
        _ => Tope::Ninguno,
    };
    let mut estado = 0x2545_f491u32;
    let mut pesos = vec![0u8; filas * k / VALORES_BLOQUE * BYTES_BLOQUE];
    for bloque in pesos.as_chunks_mut::<BYTES_BLOQUE>().0 {
        let escala = 0.002 + (siguiente(&mut estado) % 9) as f32 * 0.001;
        bloque[..2].copy_from_slice(&f32_a_f16(escala).to_le_bytes());
        for q in &mut bloque[2..] {
            *q = (siguiente(&mut estado) % 256) as u8;
        }
    }
    let w = MatQ8::nueva(Arc::new(pesos), 0, filas, k).map_err(|e| e.to_string())?;
    let x: Vec<f32> = (0..n * k)
        .map(|_| (siguiente(&mut estado) % 2001) as f32 / 1000.0 - 1.0)
        .collect();
    let nucleos = Nucleos::detectar(tope);
    for hilos in hilos_lista
        .split(',')
        .filter_map(|h| h.parse::<usize>().ok())
    {
        let mut mejor = f64::INFINITY;
        let mut sello = 0;
        con_cuadrilla(hilos, |cuad| {
            for _ in 0..12 {
                let a = Instant::now();
                let r = matmul(cuad, nucleos, &[&w], &x, Fusion::Ninguna);
                mejor = mejor.min(a.elapsed().as_secs_f64());
                sello = r.map_or(0, |r| r.first().map_or(0, |y| huella(y)));
            }
        });
        let gmac = (n * k * filas) as f64 / mejor / 1e9;
        println!(
            "nivel={} hilos={hilos} tokens={n} k={k} filas={filas} min={:.2} ms {gmac:.1} GMAC/s huella={sello:016x}",
            nucleos.nombre(),
            mejor * 1000.0
        );
    }
    Ok(())
}
