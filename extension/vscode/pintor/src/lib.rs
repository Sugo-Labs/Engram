//! Pintor con GPU del mapa del corpus de SUGO Engram (spec 5.1.0, parte 3).
//!
//! Pinta con WebGPU (wgpu, vía solo WebGPU) el mapa en 3D que la vista de la extensión ya tiene
//! calculado: fibras curvas en el espacio que brillan, cuerpos blandos con halo orientados a la
//! cámara e impulsos de luz por las fibras de los proyectos encendidos, en alto rango y comprimido
//! al final. La cámara (órbita, giro, zoom) es de JS: aquí solo llega su matriz.
//!
//! # Dueños
//! - [`ajustes`]: TODOS los números del aspecto. Los sombreadores solo los leen.
//! - [`escena`]: validación de lo que llega de JS y formato de los búferes de GPU.
//! - [`colores`]: los colores que manda JS (el pintor no decide ninguno).
//! - [`vista`]: lienzo, cámara (la matriz de `camara.js`, sin recalcular la perspectiva) y reloj (el de JS).
//! - [`sombreadores`]: fuentes WGSL y su composición.
//! - `gpu` (solo wasm): dispositivo, recursos y una pasada por módulo.
//! - `puerta` (solo wasm): la API de `wasm-bindgen` que usa la vista. Su documentación es el
//!   contrato con JS.
//!
//! Lo puro (todo menos `gpu` y `puerta`) compila también en nativo: `cargo test` prueba la
//! preparación de datos, los topes y la validación de los sombreadores sin navegador.

pub mod ajustes;
pub mod colores;
pub mod error;
pub mod escena;
pub mod sombreadores;
pub mod vista;

#[cfg(target_arch = "wasm32")]
mod gpu;
#[cfg(target_arch = "wasm32")]
pub mod puerta;
