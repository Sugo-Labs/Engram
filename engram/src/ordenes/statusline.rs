//! `engram statusline`: línea de estado de coste de contexto de Claude Code.
//!
//! Cáscara fina: lee la entrada estándar con el mismo tope de 200 ms que los hooks y deja la
//! lógica (lectura del transcript y cálculo del coste) en `engram-motor`. No lleva argumentos
//! (uno desconocido sale con 2 sin leer nada). Con argumentos válidos siempre sale con 0: una
//! línea vacía antes que romper el refresco del cliente.

use engram_motor::hooks::{emitir, entrada, linea_estado};

/// Escribe la línea de estado (o nada) y devuelve el código de salida.
pub fn ejecutar(args: &[String]) -> i32 {
    if let Err(codigo) = linea_estado::GRAMATICA.leer_en_proceso(args) {
        return codigo;
    }
    emitir(&linea_estado::ejecutar(&entrada::leer_stdin()))
}
