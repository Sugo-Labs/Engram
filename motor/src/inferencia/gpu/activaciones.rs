//! Activaciones cuantizadas a Q8_0 en vídeo ([`ActQ8Gpu`]): lo que escribe la cuantización y lee
//! el producto. Fichero propio (antes en `operaciones.rs`) porque ahora es dueño de una regla, la
//! forma activa, y `operaciones.rs` ya rondaba el tamaño máximo.
//!
//! Puerta pública: [`ActQ8Gpu`].

use super::controlador::{Bufer, Contexto};
use super::ptx::TESELA;
use crate::error::ErrorGpu;
use crate::inferencia::cuantizacion::VALORES_BLOQUE;
use std::sync::Arc;

/// Activaciones cuantizadas a Q8_0 en vídeo: enteros `[M][K]` y escalas f32 `[K/32][M]`.
///
/// `M` (las filas) y `K` forman la FORMA ACTIVA, propiedad del búfer y no del lanzamiento: el
/// núcleo del producto usa `M` como zancada de las escalas y la cuantización escribe con esa misma
/// zancada, así que los dos la toman de aquí (único dueño) y no pueden discrepar. `M` va siempre
/// redondeada al múltiplo de la tesela (cada bloque de hilos del producto calcula una tesela
/// entera).
///
/// Por qué una forma activa y no una reserva por forma: la vía GPU del reranker reserva UNA vez
/// con el tope de filas (§6.4 de la especificación) y cada pasada tiene sus filas; con
/// [`ActQ8Gpu::formar`] la pasada corta usa el mismo búfer como si se hubiera reservado a su
/// medida, sin tocar el núcleo ni los bits. Las filas de relleno (entre las reales y el múltiplo
/// de la tesela) pueden traer restos de una forma anterior: el producto las calcula y nadie las
/// lee, y cada fila de salida depende solo de su fila de entrada.
pub struct ActQ8Gpu {
    pub(super) enteros: Bufer<i8>,
    pub(super) escalas: Bufer<f32>,
    filas: usize,
    k: usize,
}

impl ActQ8Gpu {
    /// Reserva sitio para `filas` filas de `k` valores (`k` múltiplo de 32 y no nulo), que quedan
    /// como forma activa. Las filas se redondean hacia arriba al múltiplo de la tesela
    /// ([`ActQ8Gpu::filas`]).
    ///
    /// # Errors
    ///
    /// [`ErrorGpu::Uso`] si la forma no es válida o desborda el tamaño, y [`ErrorGpu`] del
    /// controlador si la reserva falla.
    pub fn reservar(
        contexto: &Arc<Contexto>,
        filas: usize,
        k: usize,
    ) -> Result<ActQ8Gpu, ErrorGpu> {
        let (filas, enteros, escalas) = medidas(filas, k)?;
        Ok(ActQ8Gpu {
            enteros: Bufer::reservar(contexto, enteros)?,
            escalas: Bufer::reservar(contexto, escalas)?,
            filas,
            k,
        })
    }

    /// Cambia la forma activa a `filas` filas (redondeadas a la tesela) de `k` valores, sin
    /// reservar nada: debe caber en lo reservado.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu::Uso`] si la forma no es válida o no cabe en la reserva; la forma activa no
    /// cambia.
    pub fn formar(&mut self, filas: usize, k: usize) -> Result<(), ErrorGpu> {
        let (redondeadas, enteros, escalas) = medidas(filas, k)?;
        if enteros > self.enteros.longitud() || escalas > self.escalas.longitud() {
            return Err(ErrorGpu::uso(format!(
                "activaciones de {filas} filas y {k} columnas: no caben en la reserva de {} enteros",
                self.enteros.longitud()
            )));
        }
        self.filas = redondeadas;
        self.k = k;
        Ok(())
    }

    /// Filas de la forma activa (múltiplo de la tesela).
    pub fn filas(&self) -> usize {
        self.filas
    }

    /// Valores por fila de la forma activa.
    pub fn k(&self) -> usize {
        self.k
    }
}

/// Filas redondeadas, enteros y escalas de una forma: la regla común de reservar y formar.
fn medidas(filas: usize, k: usize) -> Result<(usize, usize, usize), ErrorGpu> {
    if filas == 0 || k == 0 || !k.is_multiple_of(VALORES_BLOQUE) {
        return Err(ErrorGpu::uso(format!(
            "activaciones de {filas} filas y {k} columnas: K debe ser múltiplo de {VALORES_BLOQUE}"
        )));
    }
    // Con `checked`: redondear `usize::MAX` desbordaría (pánico en depuración).
    let redondeadas = filas.checked_next_multiple_of(TESELA);
    let enteros = redondeadas.and_then(|f| f.checked_mul(k));
    match (redondeadas, enteros) {
        (Some(f), Some(e)) => Ok((f, e, e / VALORES_BLOQUE)),
        _ => Err(ErrorGpu::uso(format!("{filas} filas desbordan el tamaño"))),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn las_medidas_redondean_a_la_tesela_y_rechazan_formas_invalidas() {
        assert_eq!(medidas(1, 1024).unwrap(), (128, 128 * 1024, 128 * 32));
        assert_eq!(
            medidas(6000, 4096).unwrap(),
            (6016, 6016 * 4096, 6016 * 128)
        );
        for (filas, k) in [
            (0, 1024),
            (1, 0),
            (1, 1000),
            (usize::MAX, 32),
            (1 << 60, 1 << 10),
        ] {
            assert!(
                matches!(medidas(filas, k), Err(ErrorGpu::Uso { .. })),
                "{filas} x {k}"
            );
        }
    }
}
