//! Política de dispositivo del reranker: qué se pide por entorno y qué se elige dado lo que
//! hay. Lógica PURA: no toca ninguna gráfica ni carga ninguna biblioteca. El sondeo del
//! controlador entra como un valor ([`Sondeo`]) que rellenará `inferencia/gpu` en un paso
//! posterior; aquí solo se decide, de modo que cada combinación (sin biblioteca, controlador
//! viejo, capacidad 5.2, modo prohibido...) se prueba sin gráfica en cualquier sistema.
//!
//! Las variables se leen del [`Config`](crate::config::Config) del motor (entorno del proceso + `.env`), la única
//! fuente de configuración: no hay una lectura paralela del entorno. La semántica calca la
//! de `src/device.js` (`resolveGpu`) y `src/accelerator.js` (`readChoice`), salvo lo que en
//! esta fase no existe (solo el reranker va a la GPU, y solo NVIDIA, vía CUDA).
//!
//! Por qué la GPU no se usa salvo que se pida (decisión G-4): quien actualiza no debe ver
//! cambiar la conducta ni ocupar memoria de vídeo sin haberlo pedido, y la gráfica dedicada
//! se reserva para el modelo grande; por eso `ENGRAM_DEVICE=auto` nunca la toma.
//!
//! También es dueña de la política G-1, qué hace el reranker cuando calcula en el procesador
//! (detalle en `presupuesto`).
//!
//! Troceado por responsabilidad, cada trozo con su cometido:
//! - `preferencia`: qué se pide por el entorno ([`preferencia`]).
//! - `sondeo`: lo que se sabe de la máquina, como datos ([`Plataforma`], [`Sondeo`]).
//! - `eleccion`: GPU o procesador dado lo anterior ([`elegir_con`], [`Eleccion::vigente`]).
//! - `estado`: lo que se enseña en `admin.status` y `doctor` ([`estado`]).
//! - `presupuesto`: la política G-1 ([`PresupuestoProcesador`]).
//!
//! Puerta pública: [`preferencia`], [`elegir`], [`elegir_con`], [`pide_sondeo`], [`estado`],
//! [`PresupuestoProcesador`] y los tipos de datos que los unen, reexportados aquí: quien usa la
//! política no ve el troceado.

mod eleccion;
mod estado;
mod preferencia;
mod presupuesto;
#[cfg(test)]
mod pruebas;
mod sondeo;

pub use eleccion::{elegir, elegir_con, pide_sondeo, Eleccion, Variante, CONTROLADOR_MINIMO};
pub use estado::{estado, EstadoDispositivo};
pub use preferencia::{preferencia, Fuente, Pedido, Preferencia};
pub use presupuesto::{
    CosteProcesador, PresupuestoProcesador, TramoProcesador, DOCUMENTOS_MAXIMOS_PROCESADOR,
    DOCUMENTOS_MINIMOS_PROCESADOR,
};
pub use sondeo::{DispositivoCuda, Plataforma, Sondeo};
