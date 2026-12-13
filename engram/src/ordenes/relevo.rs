//! `engram relevo`: pasa una instalación de Node 4.x a la de Rust sin tocar la de Node.
//!
//! Cáscara fina: toda la lógica (hallazgo, copia verificada del corpus y de los modelos, `.env`,
//! arranque automático) vive en `engram_motor::relevo`. Código de salida: 0 hecho o simulación,
//! 1 falló un paso, 2 no hay instalación de Node (o hay varias) o uso erróneo, 3 una precondición
//! no se cumple y no se ha tocado nada.

use engram_motor::relevo::consola::ejecutar_proceso;

/// Ejecuta el relevo con los argumentos que siguen a `relevo`.
pub fn ejecutar(args: &[String]) -> i32 {
    ejecutar_proceso(args)
}
