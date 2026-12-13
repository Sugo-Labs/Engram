//! `engram hook <nombre>`: reparte al hook del motor.

use engram_motor::hooks;

/// Ejecuta el hook nombrado. Sin nombre o con algo de más: uso por stderr y código 2, sin leer la
/// entrada estándar.
pub fn ejecutar(args: &[String]) -> i32 {
    match hooks::GRAMATICA.leer_en_proceso(args) {
        Ok(l) => match l.posicionales().first() {
            Some(nombre) => hooks::ejecutar_proceso(nombre),
            None => hooks::GRAMATICA.rechazar(&mut std::io::stderr(), "falta el nombre del hook"),
        },
        Err(codigo) => codigo,
    }
}
