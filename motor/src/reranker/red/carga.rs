//! Carga del modelo: hiperparámetros y pesos del GGUF, validando arquitectura y formas.

use super::{Bert, Capa, Config, Motor, Norma};
use crate::error::{ErrorInferencia, ErrorReranker};
use crate::inferencia::gguf::Gguf;
use crate::inferencia::nucleos::Nucleos;
use crate::inferencia::{no_soportado, validar_capas};

fn norma(g: &Gguf, prefijo: &str, n: usize) -> Result<Norma, ErrorInferencia> {
    Ok(Norma {
        peso: g.vector_f32(&format!("{prefijo}.weight"), n)?,
        sesgo: g.vector_f32(&format!("{prefijo}.bias"), n)?,
    })
}

impl Bert {
    /// Lee hiperparámetros y pesos del GGUF validando arquitectura y formas.
    ///
    /// # Errors
    ///
    /// [`ErrorReranker`] si el GGUF no es una arquitectura BERT soportada, falta algún tensor o una
    /// forma no cuadra.
    pub fn cargar(g: &Gguf, nucleos: Nucleos) -> Result<Bert, ErrorReranker> {
        if g.texto("general.architecture")? != "bert" {
            return no_soportado("arquitectura distinta de bert");
        }
        if g.logico_o("bert.attention.causal", true) {
            return no_soportado("solo se soporta atención no causal (encoder)");
        }
        let u = |k: &str| g.natural(k).map(|v| v as usize);
        let n_embd = u("bert.embedding_length")?;
        let n_cab = u("bert.attention.head_count")?;
        let cfg = Config {
            n_embd,
            n_capas: u("bert.block_count")?,
            n_cab,
            n_ff: u("bert.feed_forward_length")?,
            n_vocab: g.lista("tokenizer.ggml.tokens")?.len(),
            n_posiciones: u("bert.context_length")?,
            eps: g.real_f32_positivo("bert.attention.layer_norm_epsilon")?,
        };
        if n_cab == 0
            || n_embd == 0
            || cfg.n_ff == 0
            || !n_embd.is_multiple_of(n_cab)
            || !n_embd.is_multiple_of(32)
            || !cfg.n_ff.is_multiple_of(32)
        {
            return no_soportado("dimensiones del modelo incoherentes");
        }
        validar_capas(cfg.n_capas)?;
        // Sin `with_capacity(n_capas)`: dato del fichero sin validar; el bucle falla limpio en la
        // primera capa ausente.
        let mut capas = Vec::new();
        for i in 0..cfg.n_capas {
            let t = |s: &str| format!("blk.{i}.{s}");
            let m = |s: &str, cols: usize, filas: usize| g.matriz_q8(&t(s), cols, filas);
            let v = |s: &str, n: usize| g.vector_f32(&t(s), n);
            capas.push(Capa {
                wq: m("attn_q.weight", n_embd, n_embd)?,
                bq: v("attn_q.bias", n_embd)?,
                wk: m("attn_k.weight", n_embd, n_embd)?,
                bk: v("attn_k.bias", n_embd)?,
                wv: m("attn_v.weight", n_embd, n_embd)?,
                bv: v("attn_v.bias", n_embd)?,
                wo: m("attn_output.weight", n_embd, n_embd)?,
                bo: v("attn_output.bias", n_embd)?,
                norma_atencion: norma(g, &t("attn_output_norm"), n_embd)?,
                arriba: m("ffn_up.weight", n_embd, cfg.n_ff)?,
                b_arriba: v("ffn_up.bias", cfg.n_ff)?,
                abajo: m("ffn_down.weight", cfg.n_ff, n_embd)?,
                b_abajo: v("ffn_down.bias", n_embd)?,
                norma_salida: norma(g, &t("layer_output_norm"), n_embd)?,
            });
        }
        // Las escalas f32 de los pesos se calculan ahora y no en el primer producto.
        for c in &capas {
            for m in [&c.wq, &c.wk, &c.wv, &c.wo, &c.arriba, &c.abajo] {
                m.precalentar();
            }
        }
        let b_salida = g.vector_f32("cls.output.bias", 1)?;
        let cabezal = g.matriz_q8("cls.weight", n_embd, n_embd)?;
        cabezal.precalentar();
        Ok(Bert {
            embd: g.matriz_q8("token_embd.weight", n_embd, cfg.n_vocab)?,
            posiciones: g.matriz_f32("position_embd.weight", n_embd, cfg.n_posiciones)?,
            tipo: g.vector_f32("token_types.weight", n_embd)?,
            norma_embd: norma(g, "token_embd_norm", n_embd)?,
            capas,
            cabezal,
            b_cabezal: g.vector_f32("cls.bias", n_embd)?,
            salida: g.vector_f32("cls.output.weight", n_embd)?,
            b_salida: b_salida.first().copied().unwrap_or(0.0),
            cfg,
            nucleos,
            motor: Motor::Procesador,
        })
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::inferencia::nucleos::Tope;
    use crate::inferencia::pruebas_gguf::ConstructorGguf;

    /// Un `block_count` fuera de rango se rechaza como GGUF no válido antes de reservar nada.
    #[test]
    fn un_numero_de_capas_absurdo_se_rechaza_sin_reservar() {
        for capas in [0, crate::inferencia::MAX_CAPAS as u64 + 1, u64::MAX / 2] {
            let g = ConstructorGguf::default()
                .texto("general.architecture", "bert")
                .logico("bert.attention.causal", false)
                .natural("bert.embedding_length", 64)
                .natural("bert.attention.head_count", 2)
                .natural("bert.block_count", capas)
                .natural("bert.feed_forward_length", 64)
                .natural("bert.context_length", 512)
                .textos("tokenizer.ggml.tokens", &["a".to_owned()])
                .real("bert.attention.layer_norm_epsilon", 1e-12)
                .construir();
            let e = Bert::cargar(&g, Nucleos::detectar(Tope::Escalar))
                .err()
                .expect("debe rechazarse");
            assert!(e.to_string().contains("GGUF no válido"), "{capas}: {e}");
        }
    }
}
