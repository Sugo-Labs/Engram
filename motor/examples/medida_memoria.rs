//! Memoria residente del embebedor o del reranker en cada fase de su vida: antes de
//! cargar, cargado, tras la primera pasada de un lote de producción, tras varias pasadas
//! y su pico. Una fase por línea, en MB.
//!
//! Uso: `cargo run --release --example medida_memoria -- <rer|emb> <lotes> [hilos] [pasadas]`
//! - `<lotes>`: el mismo fichero que `banco_inferencia` (bloques `#LOTE`); se usa el último
//!   lote (el de lesson más larga). El reranker puntúa sus documentos de una vez; el
//!   embebedor los embebe uno a uno (es lo que hace el recall al guardar o reindexar).
//!
//! Va en un proceso por modelo y por medida porque la memoria residente de un proceso
//! arrastra lo que hubo antes (el asignador no la devuelve entera): para comparar dos
//! versiones se ejecuta el binario de cada una en procesos nuevos.

#[path = "comun/mod.rs"]
mod comun;
#[path = "../tests/embeddings_comun/mod.rs"]
mod embeddings_comun;
#[path = "../tests/reranker_comun/mod.rs"]
mod reranker_comun;

use comun::{leer_lotes, memoria_mb};
use embeddings_comun::ruta_gguf;
use engram_motor::embeddings::{Embebedor, Opciones as OpcionesEmb};
use engram_motor::inferencia::hilos::hilos_por_defecto;
use engram_motor::reranker::{Opciones as OpcionesRer, Reranker};
use reranker_comun::ruta_gguf_reranker;

fn fase(nombre: &str) {
    let (actual, pico) = memoria_mb();
    println!("{nombre:<28} residente {actual:>8.1} MB   pico {pico:>8.1} MB");
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let modelo = args.get(1).map(String::as_str).ok_or("falta rer|emb")?;
    let lotes = leer_lotes(args.get(2).ok_or("falta el fichero de lotes")?)?;
    let hilos: Option<usize> = args.get(3).and_then(|h| h.parse().ok());
    let pasadas: usize = args.get(4).and_then(|p| p.parse().ok()).unwrap_or(3);
    let lote = lotes.last().ok_or("el fichero no tiene lotes")?;
    let documentos: Vec<&str> = lote.documentos.iter().map(String::as_str).collect();
    fase("antes de cargar");
    match modelo {
        "rer" => {
            let o = OpcionesRer {
                hilos: hilos.unwrap_or_else(hilos_por_defecto),
                ..OpcionesRer::default()
            };
            let r = Reranker::cargar(&ruta_gguf_reranker(), o).map_err(|e| e.to_string())?;
            fase("cargado");
            r.puntuar(&lote.consulta, &documentos)
                .map_err(|e| e.to_string())?;
            fase("tras 1 lote");
            for _ in 1..pasadas {
                r.puntuar(&lote.consulta, &documentos)
                    .map_err(|e| e.to_string())?;
            }
            fase("tras varios lotes");
        }
        "emb" => {
            let o = OpcionesEmb {
                hilos: hilos.unwrap_or_else(hilos_por_defecto),
                ..OpcionesEmb::default()
            };
            let e = Embebedor::cargar(&ruta_gguf(), o).map_err(|e| e.to_string())?;
            fase("cargado");
            for d in &documentos {
                e.embeber(d).map_err(|e| e.to_string())?;
            }
            fase("tras 1 lote");
            for _ in 1..pasadas {
                for d in &documentos {
                    e.embeber(d).map_err(|e| e.to_string())?;
                }
            }
            fase("tras varios lotes");
            // Un texto largo (unos 900 tokens) fuerza las pasadas de 1024 tokens.
            e.embeber(
                &documentos
                    .iter()
                    .take(8)
                    .copied()
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
            .map_err(|e| e.to_string())?;
            fase("tras un texto largo");
        }
        otro => return Err(format!("modelo desconocido {otro}: rer o emb")),
    }
    Ok(())
}
