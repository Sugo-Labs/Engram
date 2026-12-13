//! `engram panel`: abre el panel local.
//!
//! Cáscara fina: toda la lógica vive en `engram_motor::consola::panel`. Sustituye a `bin/panel.js`,
//! pero NO sirve nada por su cuenta: el panel lo sirve el demonio y esta orden solo se asegura de que
//! esté en marcha, imprime la URL y abre el navegador. Código de salida: 0 hecho, 1 panel no
//! disponible, 2 error de uso.

use engram_motor::consola::panel;

/// Ejecuta la orden con `args` (lo que sigue a `panel`).
pub fn ejecutar(args: &[String]) -> i32 {
    panel::ejecutar_proceso(args)
}
