//! Tokenizador Unigram (SentencePiece, `tokenizer.ggml.model = "t5"` en el GGUF) con la
//! segmentación de llama.cpp: normalización con la `charsmap` del modelo y mejor camino
//! de Viterbi sobre las puntuaciones de las piezas.
//!
//! Porte de `llm_tokenizer_ugm_session::tokenize` (`llama-vocab.cpp`), que a su vez sigue
//! el Viterbi de SentencePiece: se avanza de carácter en carácter; en cada posición se
//! recorre el trie de piezas por los bytes siguientes y, para cada pieza que casa, se
//! actualiza la mejor puntuación acumulada en la posición donde termina. Al final se
//! recorre hacia atrás. Lo que no casa con ninguna pieza se emite como `<unk>` (con
//! una puntuación de castigo) y las rachas de `<unk>` seguidas se funden en una.
//!
//! Simplificación documentada: llama.cpp, con `parse_special = false` (lo que hace
//! node-llama-cpp al tokenizar), solo parte el texto por las piezas de tipo «definida por
//! el usuario». El vocabulario de bge-reranker-v2-m3 no tiene ninguna, así que no hay
//! nada que partir; si un modelo las trajera se rechaza al cargar en vez de tokenizar mal.

use crate::error::ErrorReranker;
use crate::inferencia::gguf::{Gguf, Valor};
use crate::inferencia::{gguf_no_valido, no_soportado};
use crate::reranker::normalizador::{longitud_utf8, Normalizador};
use crate::reranker::trie::Trie;

/// Tipos de pieza del GGUF (`llama_token_type`).
const TIPO_NORMAL: i64 = 1;
const TIPO_USUARIO: i64 = 4;
const TIPO_SIN_USO: i64 = 5;

/// Longitud máxima, en bytes, de una pieza del vocabulario. Las reales (SentencePiece) miden
/// decenas de bytes. El trie baja un nivel de recursión por byte de la pieza más larga, así que
/// sin este tope un GGUF hostil con una pieza de decenas de miles de bytes desbordaba la pila
/// (un abort que `catch_unwind` no atrapa). Invariante que `Trie::construir` da por cierta.
const MAX_BYTES_PIEZA: usize = 1024;

/// Castigo que se resta a la peor puntuación del vocabulario para puntuar una pieza
/// desconocida (`unknown_token_score_penalty` de llama.cpp).
const CASTIGO_DESCONOCIDA: f32 = 10.0;

/// Tokenizador listo para usar. Inmutable: se comparte entre hilos sin candados.
pub struct Tokenizador {
    normalizador: Normalizador,
    piezas: Trie,
    /// Puntuación (log-probabilidad) de cada pieza, por id.
    puntuaciones: Vec<f32>,
    desconocida: u32,
    puntuacion_desconocida: f64,
    /// Inicio de secuencia (`<s>`, el que hace de CLS).
    pub bos: u32,
    /// Fin de secuencia (`</s>`).
    pub eos: u32,
    /// Separador entre consulta y documento (en XLM-R coincide con `eos`).
    pub sep: u32,
}

impl Tokenizador {
    /// Construye el tokenizador desde los metadatos `tokenizer.ggml.*` del GGUF.
    ///
    /// # Errors
    ///
    /// [`ErrorReranker`] si los metadatos `tokenizer.ggml.*` faltan o son inválidos, o el modelo de
    /// tokenizado no está soportado.
    pub fn desde_gguf(g: &Gguf) -> Result<Tokenizador, ErrorReranker> {
        if g.texto("tokenizer.ggml.model")? != "t5" {
            return no_soportado("solo se soporta el tokenizador Unigram (modelo `t5`)");
        }
        let textos = g.lista("tokenizer.ggml.tokens")?;
        let n = textos.len();
        let puntuaciones: Vec<f32> = g
            .lista("tokenizer.ggml.scores")?
            .iter()
            .map(|v| match v {
                Valor::Real(r) => *r as f32,
                _ => f32::NAN,
            })
            .collect();
        // Un tipo que no es entero se rechaza: con `unwrap_or(-1)` pasaba por «pieza sin tipo» y
        // el vocabulario se interpretaba mal sin aviso.
        let tipos: Option<Vec<i64>> = g
            .lista("tokenizer.ggml.token_type")?
            .iter()
            .map(Valor::como_entero)
            .collect();
        let Some(tipos) = tipos else {
            return no_soportado("tipos de pieza que no son enteros");
        };
        // Finitas: una puntuación infinita envenena la búsqueda Viterbi del Unigram igual que NaN.
        if puntuaciones.len() < n || tipos.len() < n || puntuaciones.iter().any(|p| !p.is_finite())
        {
            return no_soportado("puntuaciones o tipos de pieza incoherentes con el vocabulario");
        }
        if tipos.contains(&TIPO_USUARIO) {
            return no_soportado(
                "piezas definidas por el usuario (no soportadas por este tokenizador)",
            );
        }
        let (mut min_puntuacion, mut claves) = (f32::MAX, Vec::with_capacity(n));
        for (i, t) in textos.iter().enumerate() {
            let Valor::Texto(texto) = t else {
                return no_soportado("una pieza del vocabulario no es texto");
            };
            // llama.cpp renombra las piezas vacías para que no choquen en el mapa.
            let bytes = if texto.is_empty() {
                format!("[EMPTY_{i}]").into_bytes()
            } else {
                texto.clone().into_bytes()
            };
            if bytes.len() > MAX_BYTES_PIEZA {
                return gguf_no_valido(format!(
                    "la pieza {i} mide {} bytes (máximo {MAX_BYTES_PIEZA})",
                    bytes.len()
                ));
            }
            let tipo = tipos[i];
            if tipo == TIPO_NORMAL {
                min_puntuacion = min_puntuacion.min(puntuaciones[i]);
            }
            // Solo estas tres clases casan al segmentar; las de control y la desconocida
            // jamás salen de un texto.
            if tipo == TIPO_NORMAL || tipo == TIPO_SIN_USO {
                claves.push((bytes, i as u32));
            }
        }
        let desconocida = g.id_token("tokenizer.ggml.unknown_token_id")?;
        let (bos, eos) = (
            g.id_token("tokenizer.ggml.bos_token_id")?,
            g.id_token("tokenizer.ggml.eos_token_id")?,
        );
        // La clave lleva la errata del convertidor de llama.cpp (`seperator`).
        let clave_sep = if g.metadato("tokenizer.ggml.seperator_token_id").is_some() {
            "tokenizer.ggml.seperator_token_id"
        } else {
            "tokenizer.ggml.separator_token_id"
        };
        let sep = g.id_token(clave_sep)?;
        if [desconocida, bos, eos, sep]
            .iter()
            .any(|t| *t as usize >= n)
        {
            return no_soportado("un token especial cae fuera del vocabulario");
        }
        // Un byte inválido del charsmap se rechaza: sustituirlo por 0 normalizaría el texto con un
        // mapa corrupto sin avisar.
        let charsmap: Vec<u8> = match g.metadato("tokenizer.ggml.precompiled_charsmap") {
            Some(Valor::Lista(l)) => {
                let bytes: Option<Vec<u8>> = l
                    .iter()
                    .map(|v| v.como_entero().and_then(|b| u8::try_from(b).ok()))
                    .collect();
                let Some(bytes) = bytes else {
                    return no_soportado("charsmap con valores que no son bytes");
                };
                bytes
            }
            _ => Vec::new(),
        };
        let normalizador = Normalizador::nuevo(
            &charsmap,
            g.logico_o("tokenizer.ggml.add_space_prefix", false),
            g.logico_o("tokenizer.ggml.remove_extra_whitespaces", false),
        )?;
        Ok(Tokenizador {
            normalizador,
            piezas: Trie::nuevo(claves),
            puntuaciones,
            desconocida,
            puntuacion_desconocida: (min_puntuacion - CASTIGO_DESCONOCIDA) as f64,
            bos,
            eos,
            sep,
        })
    }

    /// Tamaño del vocabulario.
    pub fn vocabulario(&self) -> usize {
        self.puntuaciones.len()
    }

    /// Ids de `texto` sin símbolos especiales (lo que devuelve `tokenize(texto, false)` de
    /// node-llama-cpp). El texto vacío, o solo espacios, da una lista vacía.
    ///
    /// # Errors
    ///
    /// [`ErrorReranker`] si el texto no se puede normalizar ni tokenizar.
    pub fn tokenizar(&self, texto: &str) -> Result<Vec<u32>, ErrorReranker> {
        let normalizado = self.normalizador.normalizar(texto)?;
        let largo = normalizado.len();
        if largo == 0 {
            return Ok(Vec::new());
        }
        // Mejor segmentación que acaba en cada posición: (pieza, dónde empieza, puntos).
        // `f64::MIN` hace de -infinito: cualquier suma real lo supera (como `-DBL_MAX`).
        let mut mejor: Vec<(u32, usize, f64)> = vec![(self.desconocida, 0, f64::MIN); largo + 1];
        mejor[0] = (self.desconocida, 0, 0.0);
        let mut ini = 0;
        while ini < largo {
            let n_cp = longitud_utf8(normalizado[ini]).min(largo - ini);
            let base = mejor[ini].2;
            let mut hubo_caracter_entero = false;
            let mut pos = ini;
            let mut nodo = self.piezas.hijo(self.piezas.raiz(), normalizado[pos]);
            pos += 1;
            while let Some(actual) = nodo {
                if let Some(pieza) = self.piezas.valor(actual) {
                    if pos - ini == n_cp {
                        hubo_caracter_entero = true;
                    }
                    let candidata = base + self.puntuaciones[pieza as usize] as f64;
                    if candidata > mejor[pos].2 {
                        mejor[pos] = (pieza, ini, candidata);
                    }
                }
                if pos >= largo {
                    break;
                }
                nodo = self.piezas.hijo(actual, normalizado[pos]);
                pos += 1;
            }
            // Sin pieza que cubra el carácter entero: se emite `<unk>` para él.
            if !hubo_caracter_entero {
                let candidata = base + self.puntuacion_desconocida;
                let fin = ini + n_cp;
                if candidata > mejor[fin].2 {
                    mejor[fin] = (self.desconocida, ini, candidata);
                }
            }
            ini += n_cp;
        }
        // Se recorre hacia atrás fundiendo las rachas de `<unk>` en una sola.
        let mut salida = Vec::new();
        let mut previa_desconocida = false;
        let mut actual = mejor[largo];
        loop {
            let es_desconocida = actual.0 == self.desconocida;
            if !(previa_desconocida && es_desconocida) {
                salida.push(actual.0);
            }
            if actual.1 == 0 {
                break;
            }
            previa_desconocida = es_desconocida;
            actual = mejor[actual.1];
        }
        salida.reverse();
        Ok(salida)
    }

    /// Entrada de la red para una pareja: `[bos] consulta [eos] [sep] documento [eos]`, la
    /// plantilla que node-llama-cpp usa cuando el GGUF no trae plantilla de ranking. Si
    /// consulta y documento están vacíos la entrada es vacía (Node puntúa 0 sin evaluar).
    pub fn pareja(&self, consulta: &[u32], documento: &[u32]) -> Vec<u32> {
        if consulta.is_empty() && documento.is_empty() {
            return Vec::new();
        }
        let mut v = Vec::with_capacity(consulta.len() + documento.len() + 4);
        v.push(self.bos);
        v.extend_from_slice(consulta);
        v.push(self.eos);
        v.push(self.sep);
        v.extend_from_slice(documento);
        v.push(self.eos);
        v
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::inferencia::pruebas_gguf::ConstructorGguf;

    /// GGUF Unigram mínimo con las piezas dadas (más cuatro especiales al principio).
    fn gguf_con_piezas(piezas: &[String]) -> Gguf {
        let mut tokens: Vec<String> = ["<unk>", "<s>", "</s>"].map(str::to_owned).to_vec();
        tokens.extend_from_slice(piezas);
        let mut tipos = vec![2, 3, 3];
        tipos.resize(tokens.len(), 1);
        let puntuaciones = vec![-1.0f32; tokens.len()];
        ConstructorGguf::default()
            .texto("tokenizer.ggml.model", "t5")
            .textos("tokenizer.ggml.tokens", &tokens)
            .reales("tokenizer.ggml.scores", &puntuaciones)
            .enteros("tokenizer.ggml.token_type", &tipos)
            .natural("tokenizer.ggml.unknown_token_id", 0)
            .natural("tokenizer.ggml.bos_token_id", 1)
            .natural("tokenizer.ggml.eos_token_id", 2)
            .natural("tokenizer.ggml.separator_token_id", 2)
            .construir()
    }

    /// Una pieza por encima del tope se rechaza al cargar (antes bajaba un nivel de recursión
    /// del trie por byte y un fichero hostil desbordaba la pila); una al tope sí carga.
    #[test]
    fn una_pieza_demasiado_larga_se_rechaza_al_cargar() {
        let g = gguf_con_piezas(&["a".repeat(MAX_BYTES_PIEZA)]);
        assert!(Tokenizador::desde_gguf(&g).is_ok());
        let g = gguf_con_piezas(&["a".repeat(MAX_BYTES_PIEZA + 1)]);
        let e = Tokenizador::desde_gguf(&g).err().expect("debe rechazarse");
        assert!(e.to_string().contains("GGUF no válido"), "{e}");
    }
}
