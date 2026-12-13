//! `engram adn`: imprime el genoma y, con `--preferencias`, el contexto de arranque de sesión.
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::adn::consola`. Funde `bin/get-adn.js` y
//! `bin/init.js`. Código de salida: 0 hecho, 1 falló, 2 error de uso.

use engram_motor::adn::consola;

/// Ejecuta la orden con `args` (lo que sigue a `adn`).
pub fn ejecutar(args: &[String]) -> i32 {
    consola::ejecutar_proceso(args)
}
