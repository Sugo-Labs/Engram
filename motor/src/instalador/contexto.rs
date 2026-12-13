//! Contexto de ejecución de una acción: el entorno (solo lectura) y la consola.
//!
//! Por qué un par y no variables globales: Node mantenía `DRY_RUN` y `ASSUME_YES` como estado de
//! proceso y las funciones de E/S los consultaban a escondidas. Aquí el plan se calcula sin
//! contexto de escritura (la simulación NO aplica nada) y cada aplicación recibe explícitamente
//! lo único que necesita: dónde está el mundo y dónde se escribe el aviso.

use super::consola::Consola;
use super::entorno::Entorno;

/// Lo que una acción necesita al aplicarse.
pub struct Contexto<'a> {
    /// El mundo exterior (directorio personal, reloj, raíz...).
    pub entorno: &'a Entorno,
    /// Dónde se escriben los avisos y el resultado.
    pub consola: &'a mut Consola,
}
