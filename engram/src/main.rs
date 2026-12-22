//! `engram`: el ejecutable único de Engram.
//!
//! Cáscara fina: aquí solo se analizan los argumentos y se reparte a la orden
//! correspondiente; TODA la lógica vive en `engram-motor` porque el demonio de Rust la
//! reutilizará. Para añadir una orden (`engram mcp`, `engram daemon`...) se crea su
//! módulo en `ordenes/` y se añade una fila a [`ordenes::ORDENES`]; este fichero no cambia.

// Cáscara fina sin FFI: ni un `unsafe` aquí; el que haga falta vive en `engram-motor`.
#![forbid(unsafe_code)]

mod ordenes;

fn main() {
    if let Err(motivo) = engram_motor::limitar_bibliotecas_al_sistema() {
        eprintln!("engram: no arranco porque Windows no me deja limitar las bibliotecas a las del sistema: {motivo}");
        std::process::exit(1);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(ordenes::despachar(&args));
}
