//! Pesos Q8_0 reempaquetados para el producto de la GPU.
//!
//! El GGUF guarda cada bloque de 32 pesos como 34 bytes (escala f16 + 32 enteros) con las escalas
//! intercaladas fila a fila. El núcleo quiere otra disposición: enteros `[N][K]` contiguos (para
//! cargarlos de 16 en 16 bytes a memoria compartida) y escalas f32 `[K/32][N]` (bloque-mayor: los
//! 128 hilos que cargan la escala de un bloque leen direcciones contiguas). Reempaquetar es lógica
//! pura, sin GPU, y se hace una vez al cargar el modelo; la conversión f16 a f32 de la escala es
//! exacta, así que la GPU multiplica por el mismo valor que el procesador.
//!
//! También sube los parámetros de las normas ([`NormaGpu`]), que no se reempaquetan: van tal cual.
//!
//! Puerta pública: [`reempaquetar`], [`PesosQ8`] (lado del procesador), [`PesosGpu`] y
//! [`NormaGpu`] (en vídeo).

use super::controlador::{Bufer, Contexto};
use crate::error::ErrorGpu;
use crate::inferencia::cuantizacion::{BYTES_BLOQUE, VALORES_BLOQUE};
use crate::inferencia::matriz::MatQ8;
use std::sync::Arc;

/// Pesos de una o varias matrices Q8_0 con la misma entrada `K`, apiladas por filas (salidas), en
/// la disposición del núcleo. `enteros` tiene `filas * cols` valores; `escalas`, `cols / 32 *
/// filas` (la escala del bloque `b` de la fila `r` está en `b * filas + r`); `sesgo`, `filas`.
#[derive(Debug, Clone, PartialEq)]
pub struct PesosQ8 {
    /// Pesos cuantizados `filas * cols`, en la disposición del núcleo.
    pub enteros: Vec<i8>,
    /// Escalas por bloque de 32 valores: la del bloque `b` de la fila `r` está en `b * filas + r`.
    pub escalas: Vec<f32>,
    /// Sesgo, uno por fila.
    pub sesgo: Vec<f32>,
    /// Salidas apiladas.
    pub filas: usize,
    /// Entrada `K` común.
    pub cols: usize,
}

/// Apila `mats` (con su sesgo cada una) en una sola matriz de pesos para el núcleo.
///
/// Por qué se concatenan (q, k y v del reranker): un solo producto de N = 3072 llena la gráfica
/// mejor que tres de 1024 y lee las activaciones una vez; la salida queda con las tres seguidas
/// por fila, que es lo que lee la atención. Todas deben compartir `K` y llevar un sesgo por fila.
///
/// # Errors
///
/// [`ErrorGpu`] si `mats` y `sesgos` no tienen la misma longitud, las matrices no comparten `K`, o
/// algún sesgo no tiene una entrada por fila.
pub fn reempaquetar(mats: &[&MatQ8], sesgos: &[&[f32]]) -> Result<PesosQ8, ErrorGpu> {
    let Some(primera) = mats.first() else {
        return Err(ErrorGpu::uso(
            "no hay matrices que reempaquetar".to_string(),
        ));
    };
    let cols = primera.cols();
    if sesgos.len() != mats.len() {
        return Err(ErrorGpu::uso(format!(
            "{} matrices y {} sesgos",
            mats.len(),
            sesgos.len()
        )));
    }
    for (m, s) in mats.iter().zip(sesgos) {
        if m.cols() != cols || s.len() != m.filas() {
            return Err(ErrorGpu::uso(format!(
                "matriz de {}x{} con {} sesgos, apilada con matrices de {cols} columnas",
                m.filas(),
                m.cols(),
                s.len()
            )));
        }
    }
    let filas: usize = mats.iter().map(|m| m.filas()).sum();
    let bloques = cols / VALORES_BLOQUE;
    let mut enteros = Vec::with_capacity(filas * cols);
    let mut escalas = vec![0f32; bloques * filas];
    let mut fila0 = 0;
    for m in mats {
        for r in 0..m.filas() {
            for bloque in m.fila(r).as_chunks::<BYTES_BLOQUE>().0 {
                // Los 2 primeros bytes son la escala f16; el resto, los enteros con signo.
                enteros.extend(bloque.iter().skip(2).map(|&b| b as i8));
            }
            for (b, &e) in m.escalas_filas(r, r + 1).iter().enumerate() {
                if let Some(hueco) = escalas.get_mut(b * filas + fila0 + r) {
                    *hueco = e;
                }
            }
        }
        fila0 += m.filas();
    }
    Ok(PesosQ8 {
        enteros,
        escalas,
        sesgo: sesgos.iter().flat_map(|s| s.iter().copied()).collect(),
        filas,
        cols,
    })
}

/// Pesos ya en memoria de vídeo: lo que consume [`super::operaciones::ProductoQ8`]. Se suben una
/// vez al cargar el modelo y viven hasta liberarlo.
pub struct PesosGpu {
    pub(super) enteros: Bufer<i8>,
    pub(super) escalas: Bufer<f32>,
    pub(super) sesgo: Bufer<f32>,
    filas: usize,
    cols: usize,
}

impl PesosGpu {
    /// Sube unos pesos reempaquetados. Comprueba que las longitudes cuadran con la forma (un
    /// `PesosQ8` armado a mano podría no cuadrar, y el núcleo leería fuera de la reserva).
    ///
    /// # Errors
    ///
    /// [`ErrorGpu`] si las longitudes de `pesos` no cuadran con su forma o falla la reserva o la
    /// subida a la gráfica.
    pub fn subir(contexto: &Arc<Contexto>, pesos: &PesosQ8) -> Result<PesosGpu, ErrorGpu> {
        let bloques = pesos.cols / VALORES_BLOQUE;
        let coherente = pesos.cols.is_multiple_of(VALORES_BLOQUE)
            && pesos.enteros.len() == pesos.filas * pesos.cols
            && pesos.escalas.len() == pesos.filas * bloques
            && pesos.sesgo.len() == pesos.filas;
        if !coherente {
            return Err(ErrorGpu::uso(format!(
                "pesos de {}x{} con {} enteros, {} escalas y {} sesgos",
                pesos.filas,
                pesos.cols,
                pesos.enteros.len(),
                pesos.escalas.len(),
                pesos.sesgo.len()
            )));
        }
        Ok(PesosGpu {
            enteros: Bufer::desde_datos(contexto, &pesos.enteros)?,
            escalas: Bufer::desde_datos(contexto, &pesos.escalas)?,
            sesgo: Bufer::desde_datos(contexto, &pesos.sesgo)?,
            filas: pesos.filas,
            cols: pesos.cols,
        })
    }

    /// Filas de salida (N del producto).
    pub fn filas(&self) -> usize {
        self.filas
    }

    /// Columnas de entrada (K del producto).
    pub fn cols(&self) -> usize {
        self.cols
    }
}

/// Parámetros de una LayerNorm en vídeo: peso y sesgo (f32 `[ancho]`) y `eps`. Lo que consume
/// [`super::operaciones::ResiduoNorma`]; se sube una vez al cargar el modelo.
pub struct NormaGpu {
    pub(super) peso: Bufer<f32>,
    pub(super) sesgo: Bufer<f32>,
    eps: f32,
}

impl NormaGpu {
    /// Sube el peso y el sesgo de una norma con su `eps`.
    ///
    /// # Errors
    ///
    /// [`ErrorGpu::Uso`] si peso y sesgo no tienen la misma longitud o están vacíos (el
    /// procesador, `operaciones::layer_norm`, no hace nada en ese caso; aquí es un error porque
    /// la gráfica no tiene forma de «no hacer nada» que no sea no lanzar), y [`ErrorGpu`] del
    /// controlador si la reserva o la copia fallan.
    pub fn subir(
        contexto: &Arc<Contexto>,
        peso: &[f32],
        sesgo: &[f32],
        eps: f32,
    ) -> Result<NormaGpu, ErrorGpu> {
        if peso.is_empty() || peso.len() != sesgo.len() {
            return Err(ErrorGpu::uso(format!(
                "norma con {} pesos y {} sesgos",
                peso.len(),
                sesgo.len()
            )));
        }
        Ok(NormaGpu {
            peso: Bufer::desde_datos(contexto, peso)?,
            sesgo: Bufer::desde_datos(contexto, sesgo)?,
            eps,
        })
    }

    /// Valores por fila que normaliza.
    pub fn ancho(&self) -> usize {
        self.peso.longitud()
    }

    /// El `eps` de la norma.
    pub fn eps(&self) -> f32 {
        self.eps
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::inferencia::cuantizacion::dequantizar_q8;
    use crate::inferencia::gpu::pruebas::matriz;

    #[test]
    fn ida_y_vuelta_con_q_k_v_concatenados() {
        let (q, k, v) = (matriz(8, 96, 1), matriz(8, 96, 2), matriz(8, 96, 3));
        let sesgos: Vec<Vec<f32>> = (0..3)
            .map(|m| (0..8).map(|i| (m * 8 + i) as f32 * 0.5 - 3.0).collect())
            .collect();
        let refs: Vec<&[f32]> = sesgos.iter().map(Vec::as_slice).collect();
        let p = reempaquetar(&[&q, &k, &v], &refs).unwrap();
        assert_eq!((p.filas, p.cols), (24, 96));
        assert_eq!(p.sesgo, sesgos.concat());
        let bloques = 96 / VALORES_BLOQUE;
        for (fila, (m, r)) in (0..24).map(|f| (f / 8, f % 8)).enumerate() {
            let origen = [&q, &k, &v][m];
            // Vuelta: entero por escala del bloque reproduce la dequantización original.
            let mut esperado = vec![0f32; 96];
            dequantizar_q8(origen.fila(r), &mut esperado);
            for (c, esperado) in esperado.iter().enumerate() {
                let vuelta = f32::from(p.enteros[fila * 96 + c])
                    * p.escalas[(c / VALORES_BLOQUE) * 24 + fila];
                assert_eq!(vuelta.to_bits(), esperado.to_bits(), "fila {fila} col {c}");
            }
            for b in 0..bloques {
                assert_eq!(p.escalas[b * 24 + fila], origen.escalas_filas(r, r + 1)[b]);
            }
        }
    }

    #[test]
    fn formas_incoherentes_dan_error_tipado() {
        let (a, b) = (matriz(4, 64, 1), matriz(4, 32, 2));
        let s = [0f32; 4];
        assert!(matches!(reempaquetar(&[], &[]), Err(ErrorGpu::Uso { .. })));
        assert!(matches!(
            reempaquetar(&[&a, &b], &[&s, &s]),
            Err(ErrorGpu::Uso { .. })
        ));
        assert!(matches!(
            reempaquetar(&[&a], &[&s[..3]]),
            Err(ErrorGpu::Uso { .. })
        ));
        assert!(matches!(
            reempaquetar(&[&a, &a], &[&s]),
            Err(ErrorGpu::Uso { .. })
        ));
    }
}
