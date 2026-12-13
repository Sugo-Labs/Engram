//! `engram actualizar`: comprobar (`--comprobar`), instalar la versión nueva, volver a la anterior
//! (`--volver`) o recuperar un corte (`--recuperar`).
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::consola::actualizar` y en el flujo del
//! actualizador. Códigos: 0 hecho o al día · 1 falló y se volvió a la anterior · 2 intervención
//! manual · 3 nada tocado · 4 uso; con `--comprobar`, 0 al día · 1 hay nueva · 5 no se pudo.

use engram_motor::consola::actualizar;

/// Ejecuta la orden con `args` (lo que sigue a `actualizar`).
pub fn ejecutar(args: &[String]) -> i32 {
    actualizar::ejecutar_proceso(args)
}
