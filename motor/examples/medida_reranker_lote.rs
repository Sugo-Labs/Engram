//! Medida del reranker en el caso de producción: un lote de 30 documentos (trigger +
//! lesson) contra una consulta corta, por pasadas con mediana, para varios números de hilos.
//!
//! Uso: `cargo run --release --example medida_reranker_lote -- <fichero> <hilos[,hilos]> [pasadas]`
//! El fichero lo escribe un script de Node que mide `src/reranker.js`: bloques `#LOTE <etiqueta>`, una línea de
//! consulta y una línea por documento con los saltos de línea escritos como `\n` literal.
//! Existe aparte de `medida_reranker` porque aquel compara contra tiempos de Node ya
//! guardados; este recibe el MISMO lote que se acaba de medir en Node, sin pasar por JSON.

#[path = "../tests/embeddings_comun/mod.rs"]
mod embeddings_comun;
#[path = "../tests/reranker_comun/mod.rs"]
mod reranker_comun;

use engram_motor::reranker::{Opciones, Reranker};
use reranker_comun::ruta_gguf_reranker;
use std::time::Instant;

fn mediana(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let fichero = args.get(1).ok_or("falta el fichero de lotes")?;
    let hilos_lista = args.get(2).map(String::as_str).unwrap_or("14");
    let pasadas: usize = args.get(3).and_then(|p| p.parse().ok()).unwrap_or(5);
    let texto = std::fs::read_to_string(fichero).map_err(|e| e.to_string())?;
    let mut lotes: Vec<(String, String, Vec<String>)> = Vec::new();
    let mut lineas = texto.lines();
    while let Some(l) = lineas.next() {
        if let Some(et) = l.strip_prefix("#LOTE ") {
            let consulta = lineas.next().unwrap_or_default().to_string();
            lotes.push((et.to_string(), consulta, Vec::new()));
        } else if let Some(u) = lotes.last_mut() {
            u.2.push(l.replace("\\n", "\n"));
        }
    }
    for hilos in hilos_lista
        .split(',')
        .filter_map(|h| h.parse::<usize>().ok())
    {
        let r = Reranker::cargar(
            &ruta_gguf_reranker(),
            Opciones {
                hilos,
                ..Opciones::default()
            },
        )
        .map_err(|e| e.to_string())?;
        r.puntuar("calentamiento", &["uno", "dos"])
            .map_err(|e| e.to_string())?;
        for (et, consulta, docs) in &lotes {
            let d: Vec<&str> = docs.iter().map(String::as_str).collect();
            r.puntuar(consulta, &d).map_err(|e| e.to_string())?;
            let mut t = Vec::new();
            for _ in 0..pasadas {
                let a = Instant::now();
                r.puntuar(consulta, &d).map_err(|e| e.to_string())?;
                t.push(a.elapsed().as_secs_f64() * 1000.0);
            }
            let m = mediana(t.clone());
            println!(
                "hilos={hilos} nivel={} lesson={et} mediana={m:.0} ms/recall {:.1} ms/pareja todas={t:.0?}",
                r.nivel(),
                m / d.len() as f64
            );
        }
    }
    Ok(())
}
