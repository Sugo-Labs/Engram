//! Banco de medida del reranker: tiempo de reordenar los lotes típicos del recall (30
//! documentos de trigger + lesson) frente a Node, y memoria residente con el modelo
//! cargado y tras soltarlo.
//!
//! Uso (con las variables de entorno de pruebas de `tests/reranker_comun/mod.rs`):
//! `cargo run --release --example medida_reranker -- <hilos[,hilos...]> [escalar|avx2|auto]`
//!
//! El tiempo de Node sale de la referencia (`ms` del lote, ver `GEN_RETIME` en
//! `tests/datos/gen_reranker.mjs`: mediana de varias pasadas con la máquina en reposo).
//! La memoria se lee con `comun::memoria_mb`; fuera de Windows se imprime NaN.

#[path = "comun/mod.rs"]
mod comun;
#[path = "../tests/embeddings_comun/mod.rs"]
mod embeddings_comun;
#[path = "../tests/reranker_comun/mod.rs"]
mod reranker_comun;

use comun::memoria_mb;
use engram_motor::inferencia::nucleos::Tope;
use engram_motor::reranker::{Opciones, Reranker};
use reranker_comun::{referencia_real, referencia_sintetica, ruta_gguf_reranker};
use std::time::Instant;

/// Pasadas por lote: la mediana aísla el tiempo del ruido puntual del sistema.
const PASADAS: usize = 3;

fn mediana(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let lista = args.get(1).map(String::as_str).unwrap_or("6,20");
    let tope = match args.get(2).map(String::as_str) {
        Some("escalar") => Tope::Escalar,
        Some("avx2") => Tope::Avx2,
        _ => Tope::Ninguno,
    };
    let tipicos: Vec<_> = [referencia_sintetica(), referencia_real()]
        .into_iter()
        .flat_map(|r| r.puntuaciones)
        .filter(|c| c.etiqueta.starts_with("tipico-"))
        .collect();
    for hilos in lista.split(',').filter_map(|h| h.parse::<usize>().ok()) {
        let (antes, _) = memoria_mb();
        let t0 = Instant::now();
        let r = Reranker::cargar(
            &ruta_gguf_reranker(),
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
        r.puntuar("calentamiento", &["uno", "dos"])
            .map_err(|e| e.to_string())?;
        println!("hilos={hilos} nivel={} carga={carga:.2}s", r.nivel());
        println!(
            "{:<16} {:>5} {:>10} {:>10} {:>9} {:>10}",
            "lote", "docs", "rust ms", "node ms", "x node", "ms/pareja"
        );
        let (mut total_rust, mut total_node) = (0.0, 0.0);
        for c in &tipicos {
            let docs: Vec<&str> = c.docs.iter().map(String::as_str).collect();
            let mut tiempos = Vec::new();
            for _ in 0..PASADAS {
                let a = Instant::now();
                r.puntuar(&c.consulta, &docs).map_err(|e| e.to_string())?;
                tiempos.push(a.elapsed().as_secs_f64() * 1000.0);
            }
            let rust = mediana(tiempos);
            let media_tokens =
                c.longitudes.iter().sum::<usize>() as f64 / c.longitudes.len() as f64;
            println!(
                "{:<16} {:>5} {:>10.0} {:>10.0} {:>8.1}x {:>10.1}  (media {media_tokens:.0} tokens/pareja)",
                c.etiqueta,
                docs.len(),
                rust,
                c.ms_node,
                c.ms_node / rust,
                rust / docs.len() as f64
            );
            total_rust += rust;
            total_node += c.ms_node;
        }
        let (trabajo, pico) = memoria_mb();
        println!(
            "total {total_rust:.0} ms Rust frente a {total_node:.0} ms Node ({:.1}x) | RSS antes {antes:.0} cargado {cargado:.0} trabajando {trabajo:.0} pico {pico:.0} MB",
            total_node / total_rust
        );
        drop(r);
        let (liberado, _) = memoria_mb();
        println!("RSS tras soltar el reranker {liberado:.0} MB");
    }
    Ok(())
}
