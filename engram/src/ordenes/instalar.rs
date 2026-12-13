//! `engram instalar`: cablea los clientes y genera los ficheros de configuración.
//!
//! Cáscara fina: toda la lógica (detección, plan, aplicación) vive en `engram-motor::instalador`, y
//! la puerta de entrada es `relevo::propuesta`, que en la primera instalación detecta una 4.x y
//! pregunta si se traslada (sin 4.x, o fuera de la primera instalación, es el instalador tal cual).
//! Mismos modos que `node bin/init-engram.js`: `--yes`, `--apply`, `--dry-run`, `--agents-md` y
//! `--help`, con la misma salida de texto y los mismos códigos de salida.

use engram_motor::relevo::propuesta::ejecutar_proceso;

/// Ejecuta el instalador sobre el proceso en marcha y devuelve el código de salida.
pub fn ejecutar(args: &[String]) -> i32 {
    ejecutar_proceso(args)
}
