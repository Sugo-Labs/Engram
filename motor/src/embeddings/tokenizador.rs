//! Tokenizador BPE byte-level (`tokenizer.ggml.model = "gpt2"`) construido desde el GGUF.
//!
//! Tubería idéntica a la que ejecuta `node-llama-cpp` (llama.cpp con
//! `parse_special = false`) más la marca de fin que el embebedor exige:
//! 1. partición por los tokens USER_DEFINED (llama.cpp los aísla incluso sin
//!    `parse_special`; los CONTROL como `<|endoftext|>` escritos en el texto se trocean
//!    como texto normal);
//! 2. pre-tokenizador qwen2 por fragmento ([`super::pretok`]);
//! 3. codificación byte-level de GPT-2;
//! 4. BPE por rangos de `merges`: el par de menor rango primero y, en empate, el de más
//!    a la izquierda (cola de prioridad con entradas obsoletas descartadas, como
//!    llama.cpp);
//! 5. BOS/EOS según `add_bos_token`/`add_eos_token` (Qwen3-Embedding: solo EOS, y su
//!    ausencia hunde el coseno a 0,55: es obligatoria).
//!
//! Por qué el BPE trabaja con ids de token y no con cadenas: cada símbolo intermedio de
//! un BPE válido es un token del vocabulario, así que las reglas de fusión se indexan
//! por `(id_izq, id_der)` y no hay que construir cadenas por cada par candidato. La cola
//! de prioridad hace el coste `O(n log n)` por palabra: la versión ingenua (recorrer
//! todos los pares tras cada fusión) es cuadrática y una «palabra» de miles de
//! caracteres sin espacios (base64, una línea minificada) tardaría segundos.

use super::pretok::trocear_qwen2;
use crate::error::ErrorEmbeddings;
use crate::inferencia::gguf::{Gguf, Valor};
use crate::inferencia::{gguf_no_valido, no_soportado};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};

/// Tipo de token GGUF USER_DEFINED (enum `llama_token_type`): el único que se aísla del
/// texto con `parse_special = false`. CONTROL (3) se ignora en la partición.
const TIPO_USUARIO: i64 = 4;

/// Marca de símbolo ya fusionado dentro de una palabra.
const MUERTO: u32 = u32::MAX;
/// Marca de «sin vecino» en la lista enlazada de símbolos.
const NINGUNO: usize = usize::MAX;

/// Fusión candidata en la cola: `(rango, izquierdo, derecho, id_izq, id_der, id_resultado)`.
/// El orden por `(rango, izquierdo)` da «menor rango y, a igualdad, el más a la izquierda».
type Propuesta = Reverse<(u32, usize, usize, u32, u32, u32)>;

/// Fusiones descartadas por los GGUF cargados en este proceso. Un valor distinto de cero es una
/// regla BPE que llama.cpp aplicaría y nosotros no: los vectores podrían diferir de los guardados
/// sin ningún error visible, así que `health` lo enseña (en el Qwen3 real es 0).
static FUSIONES_DESCARTADAS: AtomicU64 = AtomicU64::new(0);

/// Fusiones BPE descartadas al cargar el tokenizador en este proceso.
pub fn fusiones_descartadas_en_proceso() -> u64 {
    FUSIONES_DESCARTADAS.load(Ordering::Relaxed)
}

/// Tokenizador listo para usar (inmutable: se comparte entre hilos sin sincronizar).
pub struct Tokenizador {
    /// `(id_izq, id_der)` → `(rango, id_resultado)`.
    fusiones: HashMap<(u32, u32), (u32, u32)>,
    /// Tokens USER_DEFINED, de más largo a más corto.
    usuario: Vec<(String, u32)>,
    /// Id del token de cada byte (tabla byte-level de GPT-2).
    id_byte: [u32; 256],
    bos: Option<u32>,
    eos: Option<u32>,
    n_vocab: usize,
    descartadas: usize,
}

/// Fragmento tras la partición: texto pendiente de BPE o token ya resuelto.
enum Fragmento<'a> {
    Texto(&'a str),
    Token(u32),
}

/// Tabla byte → carácter de la codificación byte-level de GPT-2: los bytes imprimibles
/// (`!`..`~`, `¡`..`¬`, `®`..`ÿ`) se representan a sí mismos; el resto se desplaza a
/// U+0100 y siguientes en orden. Así cualquier secuencia de bytes es texto sin espacios
/// ni controles.
fn tabla_bytes() -> [char; 256] {
    let mut t = ['\0'; 256];
    let mut extra = 0u32;
    for (b, hueco) in t.iter_mut().enumerate() {
        let imprimible =
            (0x21..=0x7E).contains(&b) || (0xA1..=0xAC).contains(&b) || (0xAE..=0xFF).contains(&b);
        let cp = if imprimible {
            b as u32
        } else {
            extra += 1;
            255 + extra
        };
        // cp <= 0x143: siempre es un char válido; el respaldo solo satisface al tipo.
        *hueco = char::from_u32(cp).unwrap_or('\u{FFFD}');
    }
    t
}

impl Tokenizador {
    /// Construye vocabulario, reglas BPE y tokens de usuario; valida modelo y pre-tokenizador.
    ///
    /// # Errors
    ///
    /// [`ErrorEmbeddings`] si el modelo o el pre-tokenizador no están soportados o los metadatos
    /// del vocabulario faltan o son inválidos.
    pub fn desde_gguf(g: &Gguf) -> Result<Tokenizador, ErrorEmbeddings> {
        if g.texto("tokenizer.ggml.model")? != "gpt2" || g.texto("tokenizer.ggml.pre")? != "qwen2" {
            return no_soportado("solo se soporta BPE gpt2 con pre-tokenizador qwen2");
        }
        let tokens = g.lista("tokenizer.ggml.tokens")?;
        let tipos = g.lista("tokenizer.ggml.token_type")?;
        let merges = g.lista("tokenizer.ggml.merges")?;
        if tokens.len() != tipos.len() {
            return no_soportado("tokens y token_type con longitudes distintas");
        }
        let mut id_de: HashMap<&str, u32> = HashMap::with_capacity(tokens.len());
        let mut usuario = Vec::new();
        for (i, (t, ty)) in tokens.iter().zip(tipos).enumerate() {
            let (Valor::Texto(texto), Some(tipo)) = (t, ty.como_entero()) else {
                return no_soportado(format!("token {i} mal formado"));
            };
            id_de.insert(texto, i as u32);
            // llama.cpp promueve a CONTROL ciertos textos con pinta de control (listas
            // FIM, EOT, EOG de `llama-vocab.cpp`); ninguno de los 6 USER_DEFINED de Qwen3
            // (`<think>`, `<tool_call>`, `<tool_response>` y sus cierres) está en esas
            // listas, así que basta con el tipo declarado. Un modelo nuevo exigiría
            // replicar esas listas.
            if tipo == TIPO_USUARIO {
                // Causa raíz: con el texto vacío `find("")` acierta siempre en 0 y `particionar`
                // no avanza, así que apilaba fragmentos hasta agotar la memoria. Un token de
                // usuario vacío solo puede venir de un GGUF corrupto u hostil.
                if texto.is_empty() {
                    return gguf_no_valido(format!("el token de usuario {i} está vacío"));
                }
                usuario.push((texto.clone(), i as u32));
            }
        }
        // Mismo criterio que `cache_special_tokens`: más largo primero (los 6 de Qwen3
        // tienen longitudes distintas, así que el orden queda fijado).
        usuario.sort_by_key(|(texto, _)| Reverse(texto.len()));

        let letras = tabla_bytes();
        let mut id_byte = [0u32; 256];
        for (b, c) in letras.iter().enumerate() {
            let mut buf = [0u8; 4];
            let Some(&id) = id_de.get(&*c.encode_utf8(&mut buf)) else {
                return no_soportado(format!("el vocabulario no trae el token del byte {b}"));
            };
            id_byte[b] = id;
        }

        let mut fusiones = HashMap::with_capacity(merges.len());
        let mut descartadas = 0usize;
        for (rango, m) in merges.iter().enumerate() {
            let Valor::Texto(m) = m else {
                return no_soportado("merge que no es cadena");
            };
            // Los tokens byte-level nunca contienen ' ' (el espacio es 'Ġ'), así que el
            // separador no es ambiguo.
            let ids = m.split_once(' ').and_then(|(a, b)| {
                Some((
                    *id_de.get(a)?,
                    *id_de.get(b)?,
                    *id_de.get(format!("{a}{b}").as_str())?,
                ))
            });
            match ids {
                // En un BPE válido el resultado de cada fusión es un token. Una regla cuyo
                // resultado no lo fuese se descarta (y se cuenta): llama.cpp la aplicaría y
                // luego rompería el símbolo byte a byte; no ocurre en el Qwen3 real y la
                // prueba del modelo lo comprueba.
                Some((l, r, res)) => {
                    fusiones.entry((l, r)).or_insert((rango as u32, res));
                }
                None => descartadas += 1,
            }
        }
        // Si el GGUF pide la marca (`add_*_token`), su id tiene que poder leerse: antes un id
        // ausente o fuera de rango (`.ok()`) degradaba en silencio a «sin marca» y los vectores
        // salían distintos de los guardados sin ningún aviso.
        let marca = |bandera: &str, id: &str| -> Result<Option<u32>, ErrorEmbeddings> {
            if g.logico_o(bandera, false) {
                Ok(Some(g.id_token(id)?))
            } else {
                Ok(None)
            }
        };
        let bos = marca(
            "tokenizer.ggml.add_bos_token",
            "tokenizer.ggml.bos_token_id",
        )?;
        let eos = marca(
            "tokenizer.ggml.add_eos_token",
            "tokenizer.ggml.eos_token_id",
        )?;
        Ok(Tokenizador {
            fusiones,
            usuario,
            id_byte,
            bos,
            eos,
            n_vocab: tokens.len(),
            descartadas,
        })
    }

    /// ¿Añade la marca de fin (EOS) al tokenizar? La receta de embeddings la exige: el pooling
    /// toma el vector del ÚLTIMO token, y sin EOS ese token es otro.
    pub fn pone_eos(&self) -> bool {
        self.eos.is_some()
    }

    /// Tamaño del vocabulario.
    pub fn vocabulario(&self) -> usize {
        self.n_vocab
    }

    /// Reglas de fusión que no se pudieron indexar (0 en el Qwen3 real).
    pub fn fusiones_descartadas(&self) -> usize {
        self.descartadas
    }

    /// Suma las fusiones descartadas de este tokenizador al total del proceso que enseña `health`.
    /// Lo llama la carga real del embebedor (no la construcción, para que las pruebas con GGUF
    /// sintéticos no contaminen el contador global).
    pub(super) fn anotar_descartadas_en_proceso(&self) {
        FUSIONES_DESCARTADAS.fetch_add(self.descartadas as u64, Ordering::Relaxed);
    }

    /// Tokens USER_DEFINED reconocidos (para diagnóstico y pruebas).
    pub fn tokens_usuario(&self) -> impl Iterator<Item = &(String, u32)> {
        self.usuario.iter()
    }

    /// Ids de `texto` con la receta de producción de Engram (BOS/EOS del GGUF).
    pub fn tokenizar(&self, texto: &str) -> Vec<u32> {
        let mut sal = Vec::with_capacity(texto.len() / 3 + 2);
        sal.extend(self.bos);
        for frag in self.particionar(texto) {
            match frag {
                Fragmento::Token(id) => sal.push(id),
                Fragmento::Texto(t) => {
                    for palabra in trocear_qwen2(t) {
                        self.bpe(palabra, &mut sal);
                    }
                }
            }
        }
        sal.extend(self.eos);
        sal
    }

    /// Aísla las apariciones de tokens USER_DEFINED (más largos primero), como
    /// `tokenizer_st_partition` con `parse_special = false`.
    fn particionar<'a>(&self, texto: &'a str) -> Vec<Fragmento<'a>> {
        if texto.is_empty() {
            return Vec::new();
        }
        let mut frags = vec![Fragmento::Texto(texto)];
        for (tok, id) in &self.usuario {
            let mut nuevos = Vec::with_capacity(frags.len());
            for f in frags {
                let Fragmento::Texto(mut resto) = f else {
                    nuevos.push(f);
                    continue;
                };
                while let Some(p) = resto.find(tok.as_str()) {
                    if p > 0 {
                        nuevos.push(Fragmento::Texto(&resto[..p]));
                    }
                    nuevos.push(Fragmento::Token(*id));
                    resto = &resto[p + tok.len()..];
                }
                if !resto.is_empty() {
                    nuevos.push(Fragmento::Texto(resto));
                }
            }
            frags = nuevos;
        }
        frags
    }

    /// BPE de una palabra: un símbolo por byte, fusiones por rango con cola de prioridad
    /// y emisión de los ids resultantes.
    fn bpe(&self, palabra: &str, sal: &mut Vec<u32>) {
        // (id, anterior, siguiente) por símbolo; una fusión amplía el izquierdo y mata el derecho.
        let n = palabra.len();
        let mut sim: Vec<(u32, usize, usize)> = palabra
            .bytes()
            .enumerate()
            .map(|(i, b)| {
                (
                    self.id_byte[b as usize],
                    i.checked_sub(1).unwrap_or(NINGUNO),
                    if i + 1 < n { i + 1 } else { NINGUNO },
                )
            })
            .collect();
        // Entrada: (rango, izquierdo, derecho, id_izq, id_der, id_resultado). El orden
        // por (rango, izquierdo) da «menor rango, y a igualdad el más a la izquierda».
        let mut cola: BinaryHeap<Propuesta> = BinaryHeap::new();
        let proponer =
            |cola: &mut BinaryHeap<Propuesta>, sim: &[(u32, usize, usize)], l: usize, r: usize| {
                if l == NINGUNO || r == NINGUNO {
                    return;
                }
                let (il, ir) = (sim[l].0, sim[r].0);
                if let Some(&(rango, res)) = self.fusiones.get(&(il, ir)) {
                    cola.push(Reverse((rango, l, r, il, ir, res)));
                }
            };
        for i in 1..sim.len() {
            proponer(&mut cola, &sim, i - 1, i);
        }
        while let Some(Reverse((_, l, r, il, ir, res))) = cola.pop() {
            // Entrada obsoleta: alguno de los dos símbolos ya cambió o dejaron de ser vecinos.
            if sim[l].0 != il || sim[r].0 != ir || sim[l].2 != r {
                continue;
            }
            sim[l].0 = res;
            sim[r].0 = MUERTO;
            let siguiente = sim[r].2;
            sim[l].2 = siguiente;
            if siguiente != NINGUNO {
                sim[siguiente].1 = l;
            }
            let anterior = sim[l].1;
            proponer(&mut cola, &sim, anterior, l);
            proponer(&mut cola, &sim, l, siguiente);
        }
        sal.extend(sim.iter().map(|s| s.0).filter(|id| *id != MUERTO));
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Un GGUF hostil con un token USER_DEFINED vacío se rechaza al cargar: antes `particionar`
    /// no avanzaba nunca y apilaba fragmentos hasta agotar la memoria.
    #[test]
    fn un_token_de_usuario_vacio_se_rechaza_al_cargar() {
        use crate::inferencia::pruebas_gguf::ConstructorGguf;
        let mut tokens: Vec<String> = tabla_bytes().iter().map(|c| c.to_string()).collect();
        let mut tipos = vec![1i32; 256];
        tokens.push(String::new());
        tipos.push(4); // USER_DEFINED
        let g = ConstructorGguf::default()
            .texto("tokenizer.ggml.model", "gpt2")
            .texto("tokenizer.ggml.pre", "qwen2")
            .textos("tokenizer.ggml.tokens", &tokens)
            .enteros("tokenizer.ggml.token_type", &tipos)
            .textos("tokenizer.ggml.merges", &[])
            .construir();
        let e = Tokenizador::desde_gguf(&g).err().expect("debe rechazarse");
        assert!(e.to_string().contains("GGUF no válido"), "{e}");
        // Sin el token vacío el mismo fichero carga: el rechazo es por ese token y no por el resto.
        tokens.pop();
        tipos.pop();
        let g = ConstructorGguf::default()
            .texto("tokenizer.ggml.model", "gpt2")
            .texto("tokenizer.ggml.pre", "qwen2")
            .textos("tokenizer.ggml.tokens", &tokens)
            .enteros("tokenizer.ggml.token_type", &tipos)
            .textos("tokenizer.ggml.merges", &[])
            .construir();
        assert!(Tokenizador::desde_gguf(&g).is_ok());
    }

    #[test]
    fn tabla_bytes_gpt2() {
        let t = tabla_bytes();
        assert_eq!(t[b' ' as usize], 'Ġ');
        assert_eq!(t[b'\n' as usize], 'Ċ');
        assert_eq!(t[b'A' as usize], 'A');
        // Biyección: 256 caracteres distintos.
        let mut v: Vec<char> = t.to_vec();
        v.sort();
        v.dedup();
        assert_eq!(v.len(), 256);
    }

    /// Tokenizador diminuto a mano: bytes sueltos más las fusiones «ab» (rango 0) y
    /// «abc» (rango 1) y «bc» (rango 2), para probar el orden de las fusiones.
    fn juguete() -> Tokenizador {
        let mut id_byte = [0u32; 256];
        for (b, id) in id_byte.iter_mut().enumerate() {
            *id = b as u32;
        }
        let (a, b, c) = (b'a' as u32, b'b' as u32, b'c' as u32);
        let (ab, abc, bc) = (300, 301, 302);
        let mut fusiones = HashMap::new();
        fusiones.insert((a, b), (0, ab));
        fusiones.insert((ab, c), (1, abc));
        fusiones.insert((b, c), (2, bc));
        Tokenizador {
            fusiones,
            usuario: Vec::new(),
            id_byte,
            bos: None,
            eos: Some(999),
            n_vocab: 1000,
            descartadas: 0,
        }
    }

    #[test]
    fn la_marca_de_fin_se_declara_por_el_id() {
        assert!(juguete().pone_eos());
        let mut sin = juguete();
        sin.eos = None;
        assert!(!sin.pone_eos());
    }

    #[test]
    fn bpe_respeta_rango_y_posicion() {
        let t = juguete();
        // "abc": «ab» (rango 0) gana a «bc» (rango 2) y luego «abc».
        assert_eq!(t.tokenizar("abc"), vec![301, 999]);
        // "bcab": «ab» (rango 0) primero; «bc» (rango 2) queda a su izquierda.
        assert_eq!(t.tokenizar("bcab"), vec![302, 300, 999]);
    }

    #[test]
    fn bpe_en_empate_gana_el_mas_a_la_izquierda() {
        let mut t = juguete();
        let a = b'a' as u32;
        t.fusiones.insert((a, a), (0, 400));
        // "aaa": se fusiona primero el par izquierdo (0,1); queda [aa][a].
        assert_eq!(t.tokenizar("aaa"), vec![400, a, 999]);
        assert_eq!(t.tokenizar("aaaa"), vec![400, 400, 999]);
    }

    #[test]
    fn palabra_enorme_sin_espacios_es_rapida() {
        let t = juguete();
        let largo = "abc".repeat(200_000);
        let inicio = std::time::Instant::now();
        let ids = t.tokenizar(&largo);
        assert_eq!(ids.len(), 200_001);
        assert!(
            inicio.elapsed().as_secs() < 5,
            "el BPE debe ser casi lineal"
        );
    }
}
