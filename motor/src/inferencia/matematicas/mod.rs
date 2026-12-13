//! Funciones matemáticas propias y deterministas de la red (decisión D-43 de `MIGRACION.md`).
//!
//! Por qué existen: `exp`, `tanh`, `sin`, `cos` y `powf` de `f32` (y `exp` de `f64`) de `std`
//! delegan en la biblioteca matemática del sistema (UCRT en Windows, glibc en Linux, libm de
//! Apple en macOS), y esas bibliotecas difieren entre sí hasta 2 unidades en el último lugar
//! (medido con `examples/sonda_libm.rs`: `tanh` en el 9,7 % de las entradas de la tabla de GELU,
//! `cos`/`sin` en el 0,6-0,9 %, `exp` en el 0,06 %). Cada diferencia se amplifica a lo largo de 28
//! capas y daba vectores distintos en cada sistema, y cambiaría el día que el sistema actualizase
//! su biblioteca. Con estas funciones el mismo modelo da exactamente los mismos bits en cualquier
//! sistema y versión.
//!
//! Cómo: solo suma, resta, producto, división y operaciones sobre bits (todas idénticas en
//! cualquier procesador IEEE 754; Rust no contrae productos y sumas en FMA por su cuenta), con
//! reducción de rango y un polinomio de Taylor evaluado en `f64`. El error de la evaluación queda
//! varios órdenes por debajo del ulp de `f32`, de modo que el resultado redondeado a `f32` es el
//! correctamente redondeado salvo en entradas a menos de `1e-7` ulp de un empate: error máximo
//! menor que 1 ulp frente al valor exacto (la prueba exhaustiva `tests/matematicas_exhaustiva.rs`
//! lo mide sobre las `2^32` entradas). El método y la cota de cada función están en su módulo.
//!
//! Contrato: la red NO debe llamar a `f32::exp`, `f32::tanh`, `f32::sin`, `f32::cos`,
//! `f32::powf`, `f64::exp` ni `f64::ln` (lo vigila `clippy.toml` con `disallowed-methods`).
//! `sqrt` sí vale: la norma exige que esté correctamente redondeada, así que es idéntica en
//! todo sistema.
//!
//! - [`exponencial`]: [`exp_f32`], [`exp_f64`], [`tanh_f32`].
//! - [`fdlibm_log`]: [`ln_como_js`], código ADOPTADO (porte de `__ieee754_log` de fdlibm, el de `Math.log`
//!   de V8). Es el logaritmo de PARIDAD con JavaScript: se usa donde el resultado se guarda o se compara
//!   bit a bit con Node (PMI, IDF, juez). [`ln_f64`] es el logaritmo
//!   determinista (no igual a V8) que usa [`potencia_f32`]; la red llama a esta, no a aquel.
//! - [`logaritmo`]: [`ln_f64`], [`potencia_f32`].
//! - [`trigonometria`]: [`sin_f32`], [`cos_f32`], [`seno_coseno_f32`].

pub mod exponencial;
pub mod fdlibm_log;
pub mod logaritmo;
pub mod trigonometria;

pub use exponencial::{exp_f32, exp_f64, tanh_f32};
pub use fdlibm_log::ln_como_js;
pub use logaritmo::{ln_f64, potencia_f32};
pub use trigonometria::{cos_f32, seno_coseno_f32, sin_f32};
