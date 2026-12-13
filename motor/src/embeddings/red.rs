//! Red Qwen3 (decoder, atención causal GQA, RMSNorm, RoPE NEOX, SwiGLU) para embeddings:
//! pasada hacia delante completa, pooling del ÚLTIMO token y normalización L2.
//!
//! Grafo calcado de llama.cpp (`src/models/qwen3.cpp`) y de la numérica de ggml-cpu:
//! - activaciones cuantizadas a Q8_0 antes de cada producto (como ggml con pesos Q8_0);
//! - RMSNorm con suma en f64 y escala `1 / sqrtf(media + eps)` en f32;
//! - RoPE con thetas acumuladas por producto en f32 (`ggml_rope_cache_init`);
//! - caché KV de llama.cpp en F16: se emula redondeando K, V (y Q, que ggml convierte al
//!   tipo de K para el producto) a la rejilla f16;
//! - en la última capa solo se propaga la fila del último token tras la atención (el
//!   `inp_out_ids` de llama.cpp): es exacto porque cada consulta es independiente.

use crate::error::{ErrorEmbeddings, ErrorInferencia, ErrorModelo};
use crate::inferencia::atencion::{atencion_causal, Geometria, CONSULTAS_RUTA_TESELADA};
use crate::inferencia::cuantizacion::{dequantizar_q8, VALORES_BLOQUE};
use crate::inferencia::gguf::Gguf;
use crate::inferencia::hilos::Cuadrilla;
use crate::inferencia::matematicas::{potencia_f32, seno_coseno_f32};
use crate::inferencia::matriz::{matmul, Fusion, MatQ8};
use crate::inferencia::nucleos::Nucleos;
use crate::inferencia::operaciones::rms_norm;
use crate::inferencia::{no_soportado, validar_capas};

/// Hiperparámetros leídos del GGUF (`qwen3.*`).
#[derive(Debug, Clone, Copy)]
pub struct Config {
    /// Ancho del modelo (dimensión del vector de salida).
    pub n_embd: usize,
    /// Número de capas.
    pub n_capas: usize,
    /// Geometría de la atención.
    pub atencion: Geometria,
    /// Ancho de la red de avance.
    pub n_ff: usize,
    /// Tamaño del vocabulario.
    pub n_vocab: usize,
    /// Épsilon de las normas RMS.
    pub eps: f32,
    /// Base de RoPE.
    pub rope_base: f32,
    /// Contexto con el que se entrenó el modelo (0 si el GGUF no lo dice).
    pub contexto_entrenamiento: usize,
}

struct Capa {
    attn_norm: Vec<f32>,
    q_norm: Vec<f32>,
    k_norm: Vec<f32>,
    ffn_norm: Vec<f32>,
    wq: MatQ8,
    wk: MatQ8,
    wv: MatQ8,
    wo: MatQ8,
    gate: MatQ8,
    up: MatQ8,
    down: MatQ8,
}

/// Modelo listo para embeber. Los pesos Q8_0 son vistas del búfer compartido del GGUF.
pub struct Qwen3 {
    cfg: Config,
    embd: MatQ8,
    capas: Vec<Capa>,
    norm_final: Vec<f32>,
    nucleos: Nucleos,
}

impl Qwen3 {
    /// Lee hiperparámetros y pesos del GGUF validando arquitectura, pooling y formas.
    ///
    /// # Errors
    ///
    /// [`ErrorEmbeddings`] si el GGUF no es una arquitectura Qwen3 con pooling `last` soportada,
    /// falta algún tensor o una forma no cuadra.
    pub fn cargar(g: &Gguf, nucleos: Nucleos) -> Result<Qwen3, ErrorEmbeddings> {
        if g.texto("general.architecture")? != "qwen3" {
            return no_soportado("arquitectura distinta de qwen3");
        }
        // pooling_type 3 = LAST en llama.cpp; solo se implementa ese.
        if g.natural("qwen3.pooling_type")? != 3 {
            return no_soportado("solo se soporta el pooling del último token (3)");
        }
        if !g.logico_o("qwen3.attention.causal", true) {
            return no_soportado("solo se soporta atención causal");
        }
        let u = |k: &str| g.natural(k).map(|v| v as usize);
        // Ausente = sin tope de contexto de entrenamiento; presente con otro tipo = GGUF mal
        // formado (antes `unwrap_or(0)` lo convertía también en «sin tope»).
        let contexto_entrenamiento = g.natural_o("qwen3.context_length", 0)? as usize;
        let n_embd = u("qwen3.embedding_length")?;
        let n_cab = u("qwen3.attention.head_count")?;
        let d_cab = u("qwen3.attention.key_length")?;
        if u("qwen3.attention.value_length")? != d_cab {
            return no_soportado("key_length distinto de value_length");
        }
        let cfg = Config {
            n_embd,
            n_capas: u("qwen3.block_count")?,
            atencion: Geometria {
                n_cab,
                n_cab_kv: u("qwen3.attention.head_count_kv")?,
                d_cab,
            },
            n_ff: u("qwen3.feed_forward_length")?,
            n_vocab: g.lista("tokenizer.ggml.tokens")?.len(),
            eps: g.real_f32_positivo("qwen3.attention.layer_norm_rms_epsilon")?,
            rope_base: g.real_f32_positivo("qwen3.rope.freq_base")?,
            contexto_entrenamiento,
        };
        let kv = cfg.atencion.n_cab_kv;
        // `n_cab == 0` pasa el resto de comprobaciones (0 es múltiplo de todo) y llegaba a
        // `chunks_exact_mut(0)` en la normalización por cabeza: pánico en lugar de rechazo.
        // Productos con `checked_mul`: con dimensiones hostiles `n_cab * d_cab` desbordaba (pánico
        // con `overflow-checks`) antes de poder validarse.
        let (Some(dq), Some(dkv)) = (n_cab.checked_mul(d_cab), kv.checked_mul(d_cab)) else {
            return no_soportado("dimensiones del modelo incoherentes");
        };
        if n_cab == 0
            || n_embd == 0
            || cfg.n_ff == 0
            || kv == 0
            || !n_cab.is_multiple_of(kv)
            || d_cab == 0
            || !d_cab.is_multiple_of(2)
            || !n_embd.is_multiple_of(VALORES_BLOQUE)
            || !cfg.n_ff.is_multiple_of(VALORES_BLOQUE)
            || !dq.is_multiple_of(VALORES_BLOQUE)
        {
            return no_soportado("dimensiones del modelo incoherentes");
        }
        validar_capas(cfg.n_capas)?;
        // Sin `with_capacity(n_capas)`: es un dato del fichero y el bucle ya falla limpio en la
        // primera capa que falte; reservar por adelantado abortaba con un `block_count` enorme.
        let mut capas = Vec::new();
        for i in 0..cfg.n_capas {
            let t = |s: &str| format!("blk.{i}.{s}.weight");
            capas.push(Capa {
                attn_norm: g.vector_f32(&t("attn_norm"), n_embd)?,
                q_norm: g.vector_f32(&t("attn_q_norm"), d_cab)?,
                k_norm: g.vector_f32(&t("attn_k_norm"), d_cab)?,
                ffn_norm: g.vector_f32(&t("ffn_norm"), n_embd)?,
                wq: g.matriz_q8(&t("attn_q"), n_embd, dq)?,
                wk: g.matriz_q8(&t("attn_k"), n_embd, dkv)?,
                wv: g.matriz_q8(&t("attn_v"), n_embd, dkv)?,
                wo: g.matriz_q8(&t("attn_output"), dq, n_embd)?,
                gate: g.matriz_q8(&t("ffn_gate"), n_embd, cfg.n_ff)?,
                up: g.matriz_q8(&t("ffn_up"), n_embd, cfg.n_ff)?,
                down: g.matriz_q8(&t("ffn_down"), cfg.n_ff, n_embd)?,
            });
        }
        // Las escalas f32 de los pesos se calculan ahora y no en el primer producto.
        for c in &capas {
            for m in [&c.wq, &c.wk, &c.wv, &c.wo, &c.gate, &c.up, &c.down] {
                m.precalentar();
            }
        }
        Ok(Qwen3 {
            embd: g.matriz_q8("token_embd.weight", n_embd, cfg.n_vocab)?,
            norm_final: g.vector_f32("output_norm.weight", n_embd)?,
            capas,
            cfg,
            nucleos,
        })
    }

    /// Hiperparámetros del modelo.
    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// Nivel de instrucciones que usan los núcleos.
    pub fn nucleos(&self) -> Nucleos {
        self.nucleos
    }

    /// Norma por cabeza + RoPE NEOX in situ sobre `x` (`n` filas de `cabezas * d_cab`).
    fn norma_y_rope(&self, x: &mut [f32], peso: &[f32], senos: &[(f32, f32)]) {
        let d = self.cfg.atencion.d_cab;
        let mitad = d / 2;
        let filas = senos.len() / mitad;
        let ancho_fila = x.len() / filas.max(1);
        for (p, fila) in x.chunks_exact_mut(ancho_fila).enumerate() {
            rms_norm(fila, peso, self.cfg.eps);
            let cs = &senos[p * mitad..(p + 1) * mitad];
            for cab in fila.chunks_exact_mut(d) {
                for (i, &(cos, sin)) in cs.iter().enumerate() {
                    let (x0, x1) = (cab[i], cab[i + mitad]);
                    cab[i] = x0 * cos - x1 * sin;
                    cab[i + mitad] = x0 * sin + x1 * cos;
                }
            }
        }
    }

    /// Tabla `(cos, sin)` por posición y par, como `ggml_rope_cache_init`: `theta = p` y
    /// se multiplica por `base^(-2/d)` en f32 en cada par (acumulado, no potencia directa:
    /// la diferencia de redondeo se nota a posiciones altas).
    ///
    /// `potencia_f32` y `seno_coseno_f32` son las propias, no `powf`/`cos`/`sin` de `std`: estas
    /// salen de la `libm` del sistema y difieren entre Windows y Linux hasta 2 ulp (`cos` y `sin`
    /// en el 0,6-0,9 % de las entradas), y esta tabla alimenta las 28 capas (decisión D-43).
    fn tabla_rope(&self, n: usize) -> Vec<(f32, f32)> {
        let mitad = self.cfg.atencion.d_cab / 2;
        let paso = potencia_f32(self.cfg.rope_base, -2.0 / self.cfg.atencion.d_cab as f32);
        let mut t = Vec::with_capacity(n * mitad);
        for p in 0..n {
            let mut theta = p as f32;
            for _ in 0..mitad {
                let (seno, coseno) = seno_coseno_f32(theta);
                t.push((coseno, seno));
                theta *= paso;
            }
        }
        t
    }

    /// Embedding L2 del último token tras la norma final (pooling `last` de llama.cpp).
    ///
    /// `toks` ya lleva la marca de fin. La cuadrilla la pone quien llama para reutilizar
    /// los mismos hilos entre textos.
    ///
    /// # Errors
    ///
    /// [`ErrorEmbeddings`] si `toks` está vacío, supera el contexto o algún id está fuera del
    /// vocabulario, o si cae un ayudante de la cuadrilla.
    pub fn embeber(&self, cuad: &Cuadrilla, toks: &[u32]) -> Result<Vec<f32>, ErrorEmbeddings> {
        let c = &self.cfg;
        let n = toks.len();
        if n == 0 {
            return Err(ErrorEmbeddings::TextoVacio);
        }
        let d = c.n_embd;
        let mut x = vec![0f32; n * d];
        for (t, &id) in toks.iter().enumerate() {
            if id as usize >= c.n_vocab {
                return Err(ErrorModelo::TokenFueraDeVocabulario {
                    id,
                    vocabulario: c.n_vocab,
                }
                .into());
            }
            dequantizar_q8(self.embd.fila(id as usize), &mut x[t * d..(t + 1) * d]);
        }
        let senos = self.tabla_rope(n);
        let falta = || ErrorEmbeddings::from(ErrorInferencia::SalidaAusente);
        // Ruta de la atención de llama.cpp según el número de consultas del texto.
        let emular = n < CONSULTAS_RUTA_TESELADA;
        let mut filas = n;
        for (il, capa) in self.capas.iter().enumerate() {
            let mut h = x.clone();
            rms_norm(&mut h, &capa.attn_norm, c.eps);
            let mut qkv = matmul(
                cuad,
                self.nucleos,
                &[&capa.wq, &capa.wk, &capa.wv],
                &h,
                Fusion::Ninguna,
            )?
            .into_iter();
            let (mut q, mut k, mut v) = match (qkv.next(), qkv.next(), qkv.next()) {
                (Some(q), Some(k), Some(v)) => (q, k, v),
                _ => return Err(falta()),
            };
            self.norma_y_rope(&mut q, &capa.q_norm, &senos);
            self.norma_y_rope(&mut k, &capa.k_norm, &senos);
            // La caché KV de llama.cpp es F16 y Q se convierte al tipo de K: la ida y
            // vuelta por f16 (escalar por 1 con redondeo) reproduce esa pérdida.
            for z in [&mut q, &mut k, &mut v] {
                self.nucleos.escalar(z, 1.0, true);
            }
            let ultima = il + 1 == c.n_capas;
            let c0 = if ultima { n - 1 } else { 0 };
            let att = atencion_causal(cuad, self.nucleos, c.atencion, emular, q, k, v, n, c0)?;
            let o = matmul(cuad, self.nucleos, &[&capa.wo], &att, Fusion::Ninguna)?
                .pop()
                .ok_or_else(falta)?;
            if ultima {
                x.drain(..c0 * d);
                filas = 1;
            }
            for (a, b) in x.iter_mut().zip(&o) {
                *a += b;
            }
            let mut h = x.clone();
            rms_norm(&mut h, &capa.ffn_norm, c.eps);
            let g = matmul(
                cuad,
                self.nucleos,
                &[&capa.gate, &capa.up],
                &h,
                Fusion::SwiGlu,
            )?
            .pop()
            .ok_or_else(falta)?;
            let dn = matmul(cuad, self.nucleos, &[&capa.down], &g, Fusion::Ninguna)?
                .pop()
                .ok_or_else(falta)?;
            for (a, b) in x.iter_mut().zip(&dn) {
                *a += b;
            }
        }
        let mut e = x[(filas - 1) * d..filas * d].to_vec();
        rms_norm(&mut e, &self.norm_final, c.eps);
        let norma = e.iter().map(|v| (v * v) as f64).sum::<f64>().sqrt() as f32;
        let norma = if norma > 0.0 { norma } else { 1.0 };
        for v in e.iter_mut() {
            *v /= norma;
        }
        // Un NaN en la norma se convertía en 1.0 y el vector envenenado se guardaba tal cual: se
        // valida la salida (mismo criterio que `reordenar` con las puntuaciones del reranker).
        if !e.iter().all(|v| v.is_finite()) {
            return Err(ErrorEmbeddings::VectorNoFinito);
        }
        Ok(e)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::inferencia::nucleos::Tope;
    use crate::inferencia::pruebas_gguf::ConstructorGguf;

    /// Metadatos coherentes de un Qwen3 diminuto con `capas` capas y sin tensores.
    fn gguf_con_capas(capas: u64) -> Gguf {
        ConstructorGguf::default()
            .texto("general.architecture", "qwen3")
            .natural("qwen3.pooling_type", 3)
            .natural("qwen3.embedding_length", 64)
            .natural("qwen3.attention.head_count", 2)
            .natural("qwen3.attention.key_length", 32)
            .natural("qwen3.attention.value_length", 32)
            .natural("qwen3.attention.head_count_kv", 2)
            .natural("qwen3.block_count", capas)
            .natural("qwen3.feed_forward_length", 64)
            .textos("tokenizer.ggml.tokens", &["a".to_owned()])
            .real("qwen3.attention.layer_norm_rms_epsilon", 1e-6)
            .real("qwen3.rope.freq_base", 10_000.0)
            .construir()
    }

    /// Un `block_count` fuera de rango se rechaza como GGUF no válido ANTES de reservar nada:
    /// antes `with_capacity(n_capas)` abortaba el proceso con una cifra enorme.
    #[test]
    fn un_numero_de_capas_absurdo_se_rechaza_sin_reservar() {
        for capas in [0, crate::inferencia::MAX_CAPAS as u64 + 1, u64::MAX / 2] {
            let g = gguf_con_capas(capas);
            let e = Qwen3::cargar(&g, Nucleos::detectar(Tope::Escalar))
                .err()
                .expect("debe rechazarse");
            assert!(e.to_string().contains("GGUF no válido"), "{capas}: {e}");
        }
        // Con un número razonable el fallo ya es el de la primera capa ausente (tensor), no ese.
        let e = Qwen3::cargar(&gguf_con_capas(1), Nucleos::detectar(Tope::Escalar))
            .err()
            .expect("sin tensores no puede cargar");
        assert!(!e.to_string().contains("block_count"), "{e}");
    }

    /// Sin cabezas de atención el resto de comprobaciones de dimensiones pasan (0 es múltiplo de
    /// todo): debe rechazarse al cargar, no entrar en pánico más tarde.
    #[test]
    fn cero_cabezas_de_atencion_se_rechaza() {
        let g = ConstructorGguf::default()
            .texto("general.architecture", "qwen3")
            .natural("qwen3.pooling_type", 3)
            .natural("qwen3.embedding_length", 64)
            .natural("qwen3.attention.head_count", 0)
            .natural("qwen3.attention.key_length", 32)
            .natural("qwen3.attention.value_length", 32)
            .natural("qwen3.attention.head_count_kv", 2)
            .natural("qwen3.block_count", 1)
            .natural("qwen3.feed_forward_length", 64)
            .textos("tokenizer.ggml.tokens", &["a".to_owned()])
            .real("qwen3.attention.layer_norm_rms_epsilon", 1e-6)
            .real("qwen3.rope.freq_base", 10_000.0)
            .construir();
        let e = Qwen3::cargar(&g, Nucleos::detectar(Tope::Escalar))
            .err()
            .expect("debe rechazarse");
        assert!(e.to_string().contains("incoherentes"), "{e}");
    }
}
