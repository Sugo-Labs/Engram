//! Banco de la inferencia común: tiempo MÍNIMO y huella bit a bit del reranker (lote de
//! producción de 30 documentos) y del embebedor (texto corto, medio y largo), por hilos y
//! por techo de instrucciones.
//!
//! Uso: `cargo run --release --example banco_inferencia -- <lotes> <hilos[,hilos]> [topes] [pasadas] [rer|emb|todo]`
//! - `<lotes>`: el mismo fichero que `medida_reranker_lote` (bloques `#LOTE <etiqueta>`, una
//!   línea de consulta y una línea por documento). Sirve cualquier texto sintético.
//! - `[topes]`: lista de `auto`, `avx2` y `escalar` (por defecto `auto`). El camino escalar
//!   es órdenes de magnitud más lento: con él se usa un juego reducido (3 documentos por
//!   lote y sin texto largo), y su huella solo es comparable con otra del escalar.
//!
//! Por qué el MÍNIMO y no la mediana: con otros trabajos compilando en la misma máquina el
//! ruido solo SUMA tiempo, así que el menor de varias pasadas cortas es la mejor estimación
//! del coste real. Para comparar dos versiones se ejecutan los dos binarios alternados en la
//! misma tanda.
//!
//! La huella (FNV-1a de los bits de cada f32) es la prueba de que una optimización no
//! cambia ni un bit: dos ejecuciones con el mismo juego y tope deben imprimir la misma, con
//! cualquier número de hilos. Es una herramienta de desarrollo, sin datos personales.

#[path = "comun/mod.rs"]
mod comun;
#[path = "../tests/embeddings_comun/mod.rs"]
mod embeddings_comun;
#[path = "../tests/reranker_comun/mod.rs"]
mod reranker_comun;

use comun::leer_lotes;
use embeddings_comun::{huella, ruta_gguf};
use engram_motor::embeddings::{Embebedor, Opciones as OpcionesEmb};
use engram_motor::inferencia::nucleos::Tope;
use engram_motor::reranker::{Opciones as OpcionesRer, Reranker};
use reranker_comun::ruta_gguf_reranker;
use std::time::Instant;

/// Mínimo en milisegundos de `pasadas` ejecuciones de `f` (al menos una) y el resultado de la
/// última. No hay pasada de calentamiento aparte: el mínimo ya descarta la primera si es peor.
fn minimo<T>(pasadas: usize, mut f: impl FnMut() -> Result<T, String>) -> Result<(f64, T), String> {
    let a = Instant::now();
    let mut ultimo = f()?;
    let mut mejor = a.elapsed().as_secs_f64() * 1000.0;
    for _ in 1..pasadas {
        let a = Instant::now();
        ultimo = f()?;
        mejor = mejor.min(a.elapsed().as_secs_f64() * 1000.0);
    }
    Ok((mejor, ultimo))
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().collect();
    let lotes = leer_lotes(args.get(1).ok_or("falta el fichero de lotes")?)?;
    let hilos_lista = args.get(2).map(String::as_str).unwrap_or("14");
    let topes = args.get(3).map(String::as_str).unwrap_or("auto");
    let pasadas: usize = args.get(4).and_then(|p| p.parse().ok()).unwrap_or(4);
    let filtro = args.get(5).map(String::as_str).unwrap_or("todo");
    let (con_reranker, con_embeddings) = (filtro != "emb", filtro != "rer");
    for nombre_tope in topes.split(',') {
        let (tope, reducido) = match nombre_tope {
            "escalar" => (Tope::Escalar, true),
            "avx2" => (Tope::Avx2, false),
            _ => (Tope::Ninguno, false),
        };
        let docs_por_lote = if reducido { 3 } else { usize::MAX };
        for hilos in hilos_lista
            .split(',')
            .filter_map(|h| h.parse::<usize>().ok())
        {
            if con_reranker {
                let reranker = Reranker::cargar(
                    &ruta_gguf_reranker(),
                    OpcionesRer {
                        hilos,
                        tope,
                        ..OpcionesRer::default()
                    },
                )
                .map_err(|e| e.to_string())?;
                for l in &lotes {
                    let d: Vec<&str> = l
                        .documentos
                        .iter()
                        .take(docs_por_lote)
                        .map(String::as_str)
                        .collect();
                    let (ms, puntos) = minimo(if reducido { 1 } else { pasadas }, || {
                        reranker.puntuar(&l.consulta, &d).map_err(|e| e.to_string())
                    })?;
                    println!(
                    "tope={nombre_tope} hilos={hilos} nivel={} reranker lesson={} docs={} min={ms:.0} ms huella={:016x}",
                    reranker.nivel(),
                    l.etiqueta,
                    d.len(),
                    huella(&puntos)
                );
                }
            }
            if !con_embeddings {
                continue;
            }
            let embebedor = Embebedor::cargar(
                &ruta_gguf(),
                OpcionesEmb {
                    hilos,
                    tope,
                    ..OpcionesEmb::default()
                },
            )
            .map_err(|e| e.to_string())?;
            let Some(primero) = lotes.first() else {
                continue;
            };
            let largo = lotes
                .last()
                .map(|l| {
                    l.documentos
                        .iter()
                        .take(8)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            // El texto medio es el documento más largo del primer lote (una lesson, no un
            // trigger): representa lo que el embebedor recibe al guardar un recuerdo.
            let medio = primero
                .documentos
                .iter()
                .max_by_key(|d| d.len())
                .cloned()
                .unwrap_or_default();
            let mut casos = vec![("corto", primero.consulta.clone()), ("medio", medio)];
            if !reducido {
                casos.push(("largo", largo));
            }
            for (nombre, texto) in casos {
                let (ms, v) = minimo(
                    if reducido {
                        1
                    } else if nombre == "largo" {
                        pasadas
                    } else {
                        pasadas.max(8)
                    },
                    || embebedor.embeber(&texto).map_err(|e| e.to_string()),
                )?;
                println!(
                    "tope={nombre_tope} hilos={hilos} nivel={} embeddings {nombre} tokens={} min={ms:.0} ms huella={:016x}",
                    embebedor.nivel(),
                    embebedor.contar_tokens(&texto),
                    huella(&v)
                );
            }
        }
    }
    Ok(())
}
