//! Órdenes de consola de nivel superior que necesitan el almacén y, algunas, un modelo cargado en
//! su propio proceso: `buscar` (porte de `bin/search.js`), `importar` (`bin/import.js`),
//! `verificar` (`bin/verify.js`), `doctor` (`bin/doctor.js`), `panel` (`bin/panel.js`, cáscara sobre el demonio) y el banco de calidad del recall:
//! `colmena` (`bin/hive.js`, cáscara sobre el demonio), `evaluar` (`bin/eval.js`) y `metamorficas` (`bin/test-metamorphic.js`), `medir-anclajes` (`bin/measure-anchors.js`) y `cambiar-embebedor` (`bin/use-embedder.js`), con [`instalacion`] como dueño de dónde escriben. Las subórdenes de `engram almacen`
//! viven en [`crate::almacen::consola`], que también es el dueño del [`Entorno`](crate::almacen::consola::Entorno) y de la
//! resolución de la base que comparten TODAS las órdenes de consola.
//!
//! Cada orden es una cáscara fina sobre un dueño del motor (recall, captura, salud, dispositivo);
//! aquí solo hay análisis de argumentos, el flujo y la presentación.
//!
//! Códigos de salida comunes (los de las órdenes de consola, D-133): 0 hecho, 1 fallo de la
//! operación, 2 error de uso, 3 la base no existe (ninguna orden crea el fichero: un `--db` mal
//! escrito crearía una base vacía y daría por buena la orden).
//!
//! Puerta pública: los módulos de las órdenes y su `ejecutar_proceso`.

pub mod actualizar;
pub mod base_temporal;
pub mod buscar;
pub mod cambiar_embebedor;
pub mod colmena;
pub mod doctor;
pub mod evaluar;
pub mod importar;
pub mod instalacion;
pub mod medir_anclajes;
pub mod metamorficas;
pub mod panel;
pub mod recuperar;
pub mod respuesta;
pub mod verificar;

#[cfg(test)]
mod pruebas_buscar;
#[cfg(test)]
mod pruebas_cambiar_embebedor;
#[cfg(test)]
mod pruebas_medir_anclajes;
#[cfg(test)]
mod pruebas_verificar;
