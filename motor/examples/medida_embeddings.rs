//! Banco de medida del embebedor: tiempo por texto (cortos reales y largos sintéticos),
//! memoria residente con el modelo cargado y tras soltarlo.
//!
//! Uso (con las variables de entorno de pruebas de `tests/embeddings_comun/mod.rs`):
//! `cargo run --release --example medida_embeddings -- <hilos[,hilos...]> [escalar|avx2|auto] [solo-largos]`
//!
//! La memoria se lee con `comun::memoria_mb` (ver `examples/comun/mod.rs`); fuera de
//! Windows se imprime NaN.

#[path = "comun/mod.rs"]
mod comun;
#[path = "../tests/embeddings_comun/mod.rs"]
mod embeddings_comun;

use comun::memoria_mb;
use embeddings_comun::{casos_cortos, casos_largos, coseno, media, ruta_gguf};
use engram_motor::embeddings::{Embebedor, Opciones};
use engram_motor::inferencia::nucleos::Tope;
use engram_motor::recall::percentil;
use std::time::Instant;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let lista = args.get(1).map(String::as_str).unwrap_or("6,20");
    let tope = match args.get(2).map(String::as_str) {
        Some("escalar") => Tope::Escalar,
        Some("avx2") => Tope::Avx2,
        _ => Tope::Ninguno,
    };
    let solo_largos = args.get(3).map(String::as_str) == Some("solo-largos");
    let cortos = if solo_largos {
        Vec::new()
    } else {
        casos_cortos()
    };
    let largos = casos_largos();
    for hilos in lista.split(',').filter_map(|h| h.parse::<usize>().ok()) {
        let (antes, _) = memoria_mb();
        let t0 = Instant::now();
        let e = Embebedor::cargar(
            &ruta_gguf(),
            Opciones {
                hilos,
                tope,
                ..Opciones::default()
            },
        )
        .map_err(|e| e.to_string())?;
        let carga = t0.elapsed().as_secs_f64();
        let (cargado, _) = memoria_mb();
        // Calentamiento: la primera pasada paga fallos de página de los pesos.
        for w in ["calentamiento", "calentamiento dos"] {
            e.embeber(w).map_err(|e| e.to_string())?;
        }
        let (mut ms, mut cos) = (Vec::new(), Vec::new());
        for c in &cortos {
            let a = Instant::now();
            let v = e.embeber(&c.texto).map_err(|e| e.to_string())?;
            ms.push(a.elapsed().as_secs_f64() * 1000.0);
            cos.push(coseno(&v, &c.guardado));
        }
        let (trabajo, pico) = memoria_mb();
        println!(
            "hilos={hilos} nivel={} carga={carga:.2}s cortos(300): media {:.1} ms p95 {:.1} ms | coseno vs guardado min {:.5} media {:.5} | RSS antes {antes:.0} cargado {cargado:.0} trabajando {trabajo:.0} pico {pico:.0} MB",
            e.nivel(),
            media(&ms),
            percentil(&ms, 0.95),
            percentil(&cos, 0.0),
            media(&cos)
        );
        println!(
            "{:<30} {:>6} {:>10} {:>10} {:>9}",
            "largo", "tokens", "rust ms", "node ms", "coseno"
        );
        for c in largos.iter().filter(|c| c.vector.is_some()) {
            let a = Instant::now();
            let v = e.embeber(&c.texto).map_err(|e| e.to_string())?;
            let rust = a.elapsed().as_secs_f64() * 1000.0;
            let cs = c.vector.as_ref().map_or(f64::NAN, |r| coseno(&v, r));
            println!(
                "{:<30} {:>6} {:>10.0} {:>10.0} {:>9.6}",
                c.etiqueta,
                c.ids.len(),
                rust,
                c.ms_node,
                cs
            );
        }
        let (tras_largos, pico) = memoria_mb();
        drop(e);
        let (liberado, _) = memoria_mb();
        println!("RSS tras los largos {tras_largos:.0} MB (pico {pico:.0}); tras soltar el embebedor {liberado:.0} MB");
    }
    Ok(())
}
