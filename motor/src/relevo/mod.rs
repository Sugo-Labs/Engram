//! Relevo desde una instalación de Node 4.x a la de Rust (`engram relevo`).
//!
//! Es un orquestador fino sobre dueños que ya existen; ninguna regla se recalcula aquí:
//! - qué rutas tiene una instalación (base, modelos, `.env`): [`crate::rutas::Rutas`];
//! - dónde vive cada GGUF según la configuración: [`crate::modelos::descarga::Modelo`];
//! - cómo se copia una base de forma consistente y verificada: `almacen::esquema::copia_previa`;
//! - cómo se migra esa copia: la primera apertura del almacén (esquema 2, con su copia previa en
//!   `pre-5.0.0/` y su anuncio);
//! - cómo se crea la raíz, se coloca el ejecutable y se cablean los clientes:
//!   [`crate::instalador::primera`];
//! - cómo se registra el arranque automático y de quién es una entrada: [`crate::servicio`].
//!
//! Reglas del dueño del producto que mandan sobre cualquier otra consideración:
//! 1. La carpeta de la instalación de Node queda INTACTA: aquí no hay ninguna operación que borre,
//!    mueva ni escriba dentro de ella (el corpus y los modelos se COPIAN). Única excepción: la marca
//!    «traslado en curso» ([`marca`]), que el propio relevo pone y retira.
//! 2. Los modelos se copian de la instalación vieja en vez de descargarse.
//! 3. Tras copiarlos se comprueba su huella SHA-256; si no cuadra, se descarta la copia y se sigue
//!    el cauce normal (`engram preparar` los descarga).
//! 4. El arranque automático se registra solo si la instalación de Node ya lo tenía.
//! 5. Las skills no se reparten.
//! 6. Sustituir la entrada de arranque de Node por la de Rust es un paso anunciado en el plan y en
//!    la salida; fuera de él, nada toca una entrada ajena.
//!
//! Un módulo por cometido:
//! - [`hallazgo`]: qué es una instalación de Node y cuál es la del usuario.
//! - [`inventario`]: la lista blanca de ficheros del usuario que se trasladan.
//! - [`marca`]: la marca «traslado en curso» de Node, que el relevo retira al confirmar.
//! - [`traslado`]: copiar UN fichero (modelo o dato reservado) con huella.
//! - [`base`]: la instantánea consistente del corpus.
//! - [`config`]: el `.env` y sus rutas internas.
//! - [`procesos`]: los procesos de esa 4.x (oídos, demonio, clientes), quién los lanzó y su limpieza.
//! - [`parada`]: parar los demonios (el de la 4.x y el de la nueva) y vigilar que no vuelven.
//! - [`recuento`]: cuántas memorias de la 4.x no están en la nueva (solo lectura).
//! - [`sello`]: de qué 4.x vienen las memorias de la nueva, para repetir esa cuenta después.
//! - [`comprobacion`]: la comprobación final antes de dar el relevo por terminado.
//! - [`flujo`]: la secuencia de pasos y sus textos; [`consola`]: la línea de órdenes.
//! - [`propuesta`]: la puerta de `engram instalar`: detecta una 4.x y pregunta si se traslada.
//!
//! Puerta pública: [`consola::ejecutar_proceso`], [`propuesta::ejecutar_proceso`],
//! [`flujo::ejecutar`], [`hallazgo::buscar`], [`hallazgo::InstalacionNode`], [`sello::leer`],
//! [`sello::memorias_sin_trasladar`].

pub mod base;
pub mod comprobacion;
pub mod config;
pub mod consola;
pub mod error;
pub mod flujo;
pub mod hallazgo;
pub mod inventario;
pub mod marca;
pub mod parada;
pub mod procesos;
pub mod propuesta;
#[cfg(test)]
mod pruebas_flujo;
pub mod recuento;
pub mod sello;
pub mod traslado;
