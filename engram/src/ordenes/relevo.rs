//! `engram relevo`: pasa una instalación de Node 4.x a la de Rust conservando intactos los datos de la de Node.
//!
//! Cáscara fina: toda la lógica (hallazgo, copia verificada del corpus y de los modelos, `.env`,
//! arranque automático) vive en `engram_motor::relevo`, que es también el dueño de los códigos de
//! salida (resumen):
//! - 0: hecho, simulación o nada que repasar.
//! - 1: falló un paso (repetir lo completa salvo que el mensaje diga otra cosa); o hecho, pero
//!   quedan clientes que siguen arrancando la 4.x; o hecho, pero sin poder comprobar que la 4.x
//!   esté parada.
//! - 2: no hay instalación de Node que relevar (o hay varias) o uso erróneo.
//! - 3: la 4.x sigue viva o en uso (clientes abiertos, procesos que no se cierran, un demonio que
//!   vuelve, memorias nuevas en su base tras la copia), `MCP_MEMORY_DB` en el entorno o en la
//!   configuración de un cliente, o la base de la nueva es la de la 4.x o cae dentro de ella.
//! - 4: hecho, pero falta bajar el modelo (`engram preparar`).
//! - 5: la instalación nueva ya tiene memorias y a la 4.x le quedan otras que no están en ella (o
//!   no se puede saber); no se ha tocado nada.

use engram_motor::relevo::consola::ejecutar_proceso;

/// Ejecuta el relevo con los argumentos que siguen a `relevo`.
pub fn ejecutar(args: &[String]) -> i32 {
    ejecutar_proceso(args)
}
