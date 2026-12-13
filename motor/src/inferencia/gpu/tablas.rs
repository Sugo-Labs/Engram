//! Tablas numéricas en memoria de vídeo: la de GELU (65 536 f32, 256 KB) y la de la exponencial
//! (512 `u64`, 4 KB: las 256 del dueño y los 256 pares f32 de la vía rápida).
//!
//! Por qué se suben y no se recalculan ni se copian: la gráfica debe dar los MISMOS bits que el
//! procesador (decisión G-2), y la forma de no tener dos versiones de una tabla es que solo
//! exista una. Se toman de su dueño (`operaciones::tabla_gelu` y `exponencial::TABLA_BITS`) al
//! cargar y las piezas de `ptx/comun.rs` las consultan con el mismo índice que el procesador. Los
//! pares de la vía rápida de la exponencial se DERIVAN de `TABLA_BITS` al subir; la disposición
//! del búfer la fija `ptx/exp_rapida.rs` (`ptx::tabla_exp`), que es quien la lee.
//!
//! Puerta pública: [`TablasGpu`].

use super::controlador::{Bufer, Contexto};
use super::ptx::tabla_exp;
use crate::error::ErrorGpu;
use crate::inferencia::operaciones::tabla_gelu;
use std::sync::Arc;

/// Las dos tablas en vídeo, listas para pasarlas a los núcleos que las consultan.
pub struct TablasGpu {
    gelu: Bufer<f32>,
    exp: Bufer<u64>,
}

impl TablasGpu {
    /// Sube las dos tablas desde sus dueños del procesador.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si la reserva o la copia fallan en el controlador.
    pub fn subir(contexto: &Arc<Contexto>) -> Result<TablasGpu, ErrorGpu> {
        Ok(TablasGpu {
            gelu: Bufer::desde_datos(contexto, tabla_gelu())?,
            exp: Bufer::desde_datos(contexto, &tabla_exp())?,
        })
    }

    /// Tabla de GELU, indexada por los bits del f16 de la entrada (65 536 entradas).
    pub fn gelu(&self) -> &Bufer<f32> {
        &self.gelu
    }

    /// Búfer de la exponencial: `TABLA_BITS` (256 entradas) y los pares de la vía rápida (otras
    /// 256), en la disposición de `ptx::tabla_exp`.
    pub fn exp(&self) -> &Bufer<u64> {
        &self.exp
    }
}
