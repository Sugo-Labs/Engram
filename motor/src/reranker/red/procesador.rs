//! La vía de procesador de las capas: implementa [`Capas`] con los productos, la atención y
//! las normas del motor, repartidos en la cuadrilla.

use super::{falta, secuencias_atencion, Bert, Capas, Norma, Pareja, FILAS_POR_UNIDAD};
use crate::error::ErrorReranker;
use crate::inferencia::atencion::{atencion_lote, Mascara};
use crate::inferencia::hilos::Cuadrilla;
use crate::inferencia::matriz::{matmul_sesgo, Fusion};
use crate::inferencia::operaciones::residuo_y_layer_norm;

/// La vía de procesador: los productos, la atención y las normas del motor, repartidos en la
/// cuadrilla.
pub(super) struct CapasProcesador<'a> {
    pub(super) bert: &'a Bert,
    pub(super) cuad: &'a Cuadrilla,
}

/// Activaciones de una pasada en el procesador.
pub(super) struct PasadaProcesador {
    /// Filas de la pasada (tras la última capa, solo las CLS).
    pub(super) x: Vec<f32>,
    /// Primera fila y número de tokens de cada pareja, para la atención y para extraer las CLS.
    pub(super) parejas: Vec<(usize, usize)>,
}

impl Capas for CapasProcesador<'_> {
    type Pasada = PasadaProcesador;

    fn empezar(
        &self,
        entrada: Vec<f32>,
        parejas: &[Pareja],
    ) -> Result<PasadaProcesador, ErrorReranker> {
        Ok(PasadaProcesador {
            x: entrada,
            parejas: parejas.iter().map(|p| (p.fila, p.toks.len())).collect(),
        })
    }

    fn norma_entrada(&self, p: &mut PasadaProcesador) -> Result<(), ErrorReranker> {
        let b = self.bert;
        self.cuad.por_filas(
            &mut p.x,
            b.cfg.n_embd,
            FILAS_POR_UNIDAD,
            &residuo_y_norma(&b.norma_embd, None, b.cfg.eps),
        )?;
        Ok(())
    }

    fn atencion_y_residuo(
        &self,
        p: &mut PasadaProcesador,
        il: usize,
        ultima: bool,
    ) -> Result<(), ErrorReranker> {
        let (b, cuad) = (self.bert, self.cuad);
        let c = &b.cfg;
        let d = c.n_embd;
        let Some(capa) = b.capas.get(il) else {
            return Err(falta());
        };
        let geo = c.geometria();
        let mut qkv = matmul_sesgo(
            cuad,
            b.nucleos,
            &[&capa.wq, &capa.wk, &capa.wv],
            &[&capa.bq, &capa.bk, &capa.bv],
            &p.x,
            Fusion::Ninguna,
        )?
        .into_iter();
        let (mut q, mut k, mut v) = match (qkv.next(), qkv.next(), qkv.next()) {
            (Some(q), Some(k), Some(v)) => (q, k, v),
            _ => return Err(falta()),
        };
        // llama.cpp ejecuta la atención del reranker con FlashAttention y, como un
        // encoder no tiene caché, convierte K y V a f16 (y Q se convierte al tipo de
        // K): la ida y vuelta por f16 reproduce esa pérdida. Sin ella las
        // puntuaciones difieren de las de Node hasta 0,18 en documentos de relevancia
        // intermedia. Misma receta que el embebedor Qwen3; medida aquí con 540
        // documentos contra Node, redondear Q también en la ruta por teselas (n >= 64)
        // bajó el error medio de 1,0e-3 a 5,6e-4 frente a dejarlo en f32.
        for z in [&mut q, &mut k, &mut v] {
            cuad.por_filas(z, d, FILAS_POR_UNIDAD, &|_, trozo| {
                b.nucleos.escalar(trozo, 1.0, true);
            })?;
        }
        let secuencias = secuencias_atencion(&p.parejas, ultima);
        let att = atencion_lote(
            cuad,
            b.nucleos,
            geo,
            Mascara::Ninguna,
            (&q, &k, &v),
            &secuencias,
        )?;
        let o = matmul_sesgo(
            cuad,
            b.nucleos,
            &[&capa.wo],
            &[&capa.bo],
            &att,
            Fusion::Ninguna,
        )?
        .pop()
        .ok_or_else(falta)?;
        if ultima {
            // Solo sigue la fila CLS de cada pareja (el pooling usa solo ella).
            p.x = p
                .parejas
                .iter()
                .flat_map(|&(fila, _)| p.x[fila * d..(fila + 1) * d].iter().copied())
                .collect();
        }
        cuad.por_filas(
            &mut p.x,
            d,
            FILAS_POR_UNIDAD,
            &residuo_y_norma(&capa.norma_atencion, Some(&o), c.eps),
        )?;
        Ok(())
    }

    fn avance_y_residuo(&self, p: &mut PasadaProcesador, il: usize) -> Result<(), ErrorReranker> {
        let (b, cuad) = (self.bert, self.cuad);
        let Some(capa) = b.capas.get(il) else {
            return Err(falta());
        };
        let g = matmul_sesgo(
            cuad,
            b.nucleos,
            &[&capa.arriba],
            &[&capa.b_arriba],
            &p.x,
            Fusion::Gelu,
        )?
        .pop()
        .ok_or_else(falta)?;
        let dn = matmul_sesgo(
            cuad,
            b.nucleos,
            &[&capa.abajo],
            &[&capa.b_abajo],
            &g,
            Fusion::Ninguna,
        )?
        .pop()
        .ok_or_else(falta)?;
        cuad.por_filas(
            &mut p.x,
            b.cfg.n_embd,
            FILAS_POR_UNIDAD,
            &residuo_y_norma(&capa.norma_salida, Some(&dn), b.cfg.eps),
        )?;
        Ok(())
    }

    fn filas_cls(&self, p: PasadaProcesador) -> Result<Vec<f32>, ErrorReranker> {
        Ok(p.x)
    }
}

/// Operación fila a fila de cada bloque de la pasada: suma el residuo (si lo hay) y aplica la
/// LayerNorm (la receta es de `operaciones::residuo_y_layer_norm`). Cada fila es independiente,
/// así que repartirlas entre hilos no cambia nada. `residuo` tiene las mismas filas que el bloque
/// de activaciones sobre el que se aplica.
pub(super) fn residuo_y_norma<'a>(
    norma: &'a Norma,
    residuo: Option<&'a [f32]>,
    eps: f32,
) -> impl Fn(usize, &mut [f32]) + Sync + 'a {
    move |fila0, trozo| {
        let ancho = norma.peso.len();
        let tramo = residuo.map(|r| r.get(fila0 * ancho..).unwrap_or_default());
        residuo_y_layer_norm(trozo, tramo, &norma.peso, &norma.sesgo, eps);
    }
}
