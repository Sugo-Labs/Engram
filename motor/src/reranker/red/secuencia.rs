//! La secuencia de la red BERT, genérica y escrita UNA vez para cualquier vía de cálculo: el
//! rasgo [`Capas`] que implementa cada vía, [`capas`] que lo recorre y la regla de las
//! secuencias de atención, común a las dos vías.

use super::Pareja;
use crate::error::ErrorReranker;
use crate::inferencia::atencion::{Secuencia as SecuenciaAtencion, CONSULTAS_RUTA_TESELADA};

/// Lo que una vía de cálculo (procesador o GPU, `red_gpu`) ofrece a la secuencia de la red.
///
/// Por qué un rasgo y no dos copias de la secuencia: la arquitectura BERT (post-norma, qué se
/// suma a qué y en qué orden) vive escrita UNA vez en [`capas`]; cada vía implementa solo
/// la media docena de pasos y puede fusionar lo que quiera dentro de uno. Despacho estático
/// (genéricos): el compilador genera una copia de `capas` por vía, sin saltos indirectos
/// en ejecución. La secuencia no añade ni reordena ninguna cuenta: cada paso hace
/// exactamente la receta de ggml que documenta el módulo.
pub(crate) trait Capas {
    /// Estado de una pasada en esta vía (las activaciones, donde vivan).
    type Pasada;
    /// Recibe las filas de entrada (suma de embeddings) de las `parejas` de la pasada. Por
    /// valor: el procesador las conserva sin copiarlas y una vía de GPU las sube y las suelta.
    fn empezar(&self, entrada: Vec<f32>, parejas: &[Pareja])
        -> Result<Self::Pasada, ErrorReranker>;
    /// LayerNorm de los embeddings.
    fn norma_entrada(&self, p: &mut Self::Pasada) -> Result<(), ErrorReranker>;
    /// Atención de la capa, producto de salida, suma del residuo y LayerNorm. Con `ultima`,
    /// solo se propaga la fila del primer token de cada pareja (el pooling usa solo el CLS).
    fn atencion_y_residuo(
        &self,
        p: &mut Self::Pasada,
        capa: usize,
        ultima: bool,
    ) -> Result<(), ErrorReranker>;
    /// Red de avance con GELU, suma del residuo y LayerNorm.
    fn avance_y_residuo(&self, p: &mut Self::Pasada, capa: usize) -> Result<(), ErrorReranker>;
    /// Las filas finales (una por pareja tras la última capa), `n_embd` valores cada una.
    fn filas_cls(&self, p: Self::Pasada) -> Result<Vec<f32>, ErrorReranker>;
}

/// Las secuencias de atención de una pasada, a partir de la primera fila y los tokens de cada
/// pareja: único dueño de la regla para las dos vías. En la última capa solo la consulta del
/// primer token (CLS). Qué ruta de la atención usa ggml (y con ella si se emula el acumulador f16)
/// depende del número TOTAL de consultas de la pareja (n), no de las que aquí se calculan, así que
/// se decide con n.
pub(in crate::reranker) fn secuencias_atencion(
    parejas: &[(usize, usize)],
    ultima: bool,
) -> Vec<SecuenciaAtencion> {
    parejas
        .iter()
        .map(|&(fila, n)| SecuenciaAtencion {
            inicio: fila,
            n,
            consultas: (0, if ultima { 1 } else { n }),
            emular: n < CONSULTAS_RUTA_TESELADA,
        })
        .collect()
}

/// La secuencia de la red BERT, escrita una sola vez para cualquier vía de cálculo.
pub(super) fn capas<C: Capas>(
    c: &C,
    entrada: Vec<f32>,
    parejas: &[Pareja],
    n_capas: usize,
) -> Result<Vec<f32>, ErrorReranker> {
    let mut p = c.empezar(entrada, parejas)?;
    c.norma_entrada(&mut p)?;
    for capa in 0..n_capas {
        c.atencion_y_residuo(&mut p, capa, capa + 1 == n_capas)?;
        c.avance_y_residuo(&mut p, capa)?;
    }
    c.filas_cls(p)
}
