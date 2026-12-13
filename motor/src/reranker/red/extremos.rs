//! Los extremos de la red, comunes a las dos vías de cálculo: la entrada (suma de embeddings,
//! que se queda en el procesador con sus tablas) y la cabeza de clasificación sobre las CLS.

use super::{falta, Bert, Pareja, FILAS_POR_UNIDAD};
use crate::error::{ErrorInferencia, ErrorModelo, ErrorReranker};
use crate::inferencia::cuantizacion::dequantizar_q8;
use crate::inferencia::hilos::Cuadrilla;
use crate::inferencia::matematicas::tanh_f32;
use crate::inferencia::matriz::{matmul_sesgo, Fusion};
use std::sync::atomic::{AtomicBool, Ordering};

impl Bert {
    /// Cabeza de clasificación sobre las filas CLS (una por pareja): el logit de cada una, antes
    /// de la sigmoide. Común a las dos vías.
    pub(super) fn logits(&self, cuad: &Cuadrilla, cls: &[f32]) -> Result<Vec<f32>, ErrorReranker> {
        let y = matmul_sesgo(
            cuad,
            self.nucleos,
            &[&self.cabezal],
            &[&self.b_cabezal],
            cls,
            Fusion::Ninguna,
        )?
        .pop()
        .ok_or_else(falta)?;
        Ok(y.chunks_exact(self.cfg.n_embd)
            .map(|fila| {
                // `tanh_f32` propia: la de `std` difiere entre sistemas (decisión D-43).
                let activada: Vec<f32> = fila.iter().map(|&v| tanh_f32(v)).collect();
                self.nucleos.punto_f32(&self.salida, &activada) + self.b_salida
            })
            .collect())
    }

    /// Embeddings de entrada de una pasada: token + tipo, después posición (el orden de las
    /// sumas es el de llama.cpp: la suma en f32 no es asociativa y 1 ulp se amplifica en 24
    /// capas). Común a todas las vías de cálculo: la tabla de tokens (272 MB) y la de
    /// posiciones se quedan en el procesador, y una vía de GPU recibiría estas filas ya sumadas.
    ///
    /// Va repartida por filas en la cuadrilla: antes corría en un solo hilo mientras los demás
    /// esperaban y era un tramo en serie de cada pasada. Cada fila depende solo de su token y
    /// su posición, así que el reparto no cambia ni un bit.
    pub(super) fn entrada(
        &self,
        cuad: &Cuadrilla,
        parejas: &[Pareja],
        filas: usize,
    ) -> Result<Vec<f32>, ErrorReranker> {
        let c = &self.cfg;
        let d = c.n_embd;
        // Token y posición de cada fila, para que el reparto por filas no necesite saber de
        // parejas. El id fuera de vocabulario se rechaza AQUÍ, antes de repartir: dentro del
        // reparto no hay cómo devolver un error.
        let mut ids = Vec::with_capacity(filas);
        let mut posiciones = Vec::with_capacity(filas);
        for p in parejas {
            for (t, &id) in p.toks.iter().enumerate() {
                if id as usize >= c.n_vocab {
                    return Err(ErrorModelo::TokenFueraDeVocabulario {
                        id,
                        vocabulario: c.n_vocab,
                    }
                    .into());
                }
                ids.push(id);
                posiciones.push(p.inicio + t);
            }
        }
        let mut x = vec![0f32; filas * d];
        // La posición ya está validada contra `n_posiciones` al armar las parejas; la bandera
        // solo cubre una tabla de posiciones más corta de lo que dice la cabecera (GGUF
        // corrupto) sin esconder el fallo, que el reparto no puede devolver.
        let tabla_corta = AtomicBool::new(false);
        cuad.por_filas(&mut x, d, FILAS_POR_UNIDAD, &|fila0, trozo| {
            let mut pos = vec![0f32; d];
            for (i, fila) in trozo.chunks_exact_mut(d).enumerate() {
                let (Some(&id), Some(&p)) = (ids.get(fila0 + i), posiciones.get(fila0 + i)) else {
                    continue;
                };
                dequantizar_q8(self.embd.fila(id as usize), fila);
                if self.posiciones.fila_en(p, &mut pos).is_err() {
                    tabla_corta.store(true, Ordering::Relaxed);
                    return;
                }
                for ((v, tipo), posicion) in fila.iter_mut().zip(&self.tipo).zip(&pos) {
                    *v = (*v + tipo) + posicion;
                }
            }
        })?;
        if tabla_corta.load(Ordering::Relaxed) {
            return Err(ErrorInferencia::Formato {
                detalle: "posición fuera de la tabla de posiciones del modelo".into(),
            }
            .into());
        }
        Ok(x)
    }
}
