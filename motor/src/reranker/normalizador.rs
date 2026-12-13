//! Normalización de texto del tokenizador Unigram (la de SentencePiece, tal como la
//! ejecuta llama.cpp): sustitución de prefijos con la tabla precompilada del GGUF,
//! espacios escapados (`▁`) y fusión de espacios repetidos.
//!
//! La tabla (`tokenizer.ggml.precompiled_charsmap`) es una `charsmap` de SentencePiece:
//! un array doble comprimido por XOR (XCDA) que, dado un prefijo del texto, dice por qué
//! cadena se sustituye (NFKC y reglas propias del modelo: ligaduras, anchura completa,
//! espacios raros...) más un bloque de cadenas terminadas en cero. Es la parte del
//! tokenizador donde más fácil es perder la paridad, por eso el recorrido sigue paso a
//! paso el de llama.cpp.

use crate::error::ErrorReranker;

/// El espacio escapado de SentencePiece: U+2581 (`▁`) en UTF-8.
const ESPACIO_ESCAPADO: [u8; 3] = [0xe2, 0x96, 0x81];

/// Tabla de sustituciones y reglas de espaciado.
pub struct Normalizador {
    /// Entradas del array doble: cada una empaqueta BASE (bits 10-30), LCHECK (bits 0-7) y
    /// LEAF (bit 8); el bit 9 marca la base «extendida» y el 31 las entradas que indexan
    /// una sustitución.
    xcda: Vec<u32>,
    /// Cadenas de sustitución terminadas en cero.
    reemplazos: Vec<u8>,
    /// Antepone un espacio escapado al texto (`add_space_prefix`).
    prefijo_espacio: bool,
    /// Descarta los espacios repetidos y los de los extremos (`remove_extra_whitespaces`).
    fusionar_espacios: bool,
}

fn corrupta<T>(detalle: &str) -> Result<T, ErrorReranker> {
    Err(ErrorReranker::TablaDeNormalizacionCorrupta {
        detalle: detalle.to_string(),
    })
}

/// Bytes que ocupa un carácter UTF-8 según su primer byte (la tabla de llama.cpp:
/// `unicode_len_utf8`); los bytes de continuación cuentan como 1.
pub fn longitud_utf8(primer_byte: u8) -> usize {
    const TABLA: [usize; 16] = [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 3, 4];
    TABLA[(primer_byte >> 4) as usize]
}

impl Normalizador {
    /// Interpreta la `charsmap` del GGUF. Vacía es válida (sin sustituciones).
    ///
    /// # Errors
    ///
    /// [`ErrorReranker`] si la `charsmap` está truncada o su tabla es inválida.
    pub fn nuevo(
        charsmap: &[u8],
        prefijo_espacio: bool,
        fusionar_espacios: bool,
    ) -> Result<Normalizador, ErrorReranker> {
        let (mut xcda, mut reemplazos) = (Vec::new(), Vec::new());
        if !charsmap.is_empty() {
            let Some(cabecera) = charsmap.get(..4) else {
                return corrupta("la tabla es más corta que su cabecera");
            };
            let mut b4 = [0u8; 4];
            b4.copy_from_slice(cabecera);
            let tam = u32::from_le_bytes(b4) as usize;
            let Some(blob) = charsmap.get(4..).and_then(|r| r.get(..tam)) else {
                return corrupta("el array doble no cabe en la tabla");
            };
            xcda = blob
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32::from_le_bytes(*c))
                .collect();
            reemplazos = charsmap.get(4 + tam..).unwrap_or(&[]).to_vec();
        }
        Ok(Normalizador {
            xcda,
            reemplazos,
            prefijo_espacio,
            fusionar_espacios,
        })
    }

    fn nodo(&self, i: usize) -> Result<u32, ErrorReranker> {
        match self.xcda.get(i) {
            Some(n) => Ok(*n),
            None => corrupta("índice fuera del array doble"),
        }
    }

    /// BASE de la entrada `i`: bits 10 en adelante, desplazados 8 más si el bit 9
    /// (base «extendida») está activo.
    fn base(&self, i: usize) -> Result<u32, ErrorReranker> {
        let p = self.nodo(i)?;
        Ok((p >> 10) << ((p & (1 << 9)) >> 6))
    }

    /// Sustitución más larga para un prefijo de `entrada[desde..]`: `(bytes de la
    /// sustitución, bytes consumidos del texto)`, o `None` si ningún prefijo tiene regla.
    fn regla(&self, entrada: &[u8], desde: usize) -> Result<Option<(&[u8], usize)>, ErrorReranker> {
        if self.xcda.is_empty() {
            return Ok(None);
        }
        // Se avanza por el array doble: el siguiente nodo es `BASE[s] ^ c`, y solo es
        // hijo del anterior si su LCHECK vale `c`.
        let mut nodo = self.base(0)? as usize;
        let (mut largo, mut desp) = (0usize, 0usize);
        for (k, &c) in entrada.iter().enumerate().skip(desde) {
            if c == 0 {
                break;
            }
            nodo ^= c as usize;
            let p = self.nodo(nodo)?;
            if p & ((1 << 31) | 0xff) != c as u32 {
                break;
            }
            let es_hoja = (p >> 8) & 1 == 1;
            nodo ^= self.base(nodo)? as usize;
            if es_hoja {
                largo = k - desde + 1;
                desp = (self.nodo(nodo)? & ((1 << 31) - 1)) as usize;
            }
        }
        if largo == 0 {
            return Ok(None);
        }
        let Some(resto) = self.reemplazos.get(desp..) else {
            return corrupta("sustitución fuera de la tabla");
        };
        let Some(fin) = resto.iter().position(|b| *b == 0) else {
            return corrupta("sustitución sin terminar");
        };
        Ok(resto.get(..fin).map(|r| (r, largo)))
    }

    /// Normaliza `texto` y devuelve los bytes resultantes (con `▁` por cada espacio).
    ///
    /// Reglas de espaciado (las de `llm_tokenizer_ugm_session::normalize`): con
    /// `fusionar_espacios` los espacios no se copian y cada tramo de texto sin espacios
    /// empieza con un `▁`; sin ella cada espacio es un `▁` y solo se antepone uno al
    /// principio si `prefijo_espacio`.
    ///
    /// # Errors
    ///
    /// [`ErrorReranker`] si el texto no se puede normalizar con la tabla cargada.
    pub fn normalizar(&self, texto: &str) -> Result<Vec<u8>, ErrorReranker> {
        let entrada = texto.as_bytes();
        let mut salida = Vec::with_capacity(entrada.len() * 3);
        let (mut espacio_puesto, mut en_palabra) = (false, false);
        let mut pos = 0;
        while pos < entrada.len() {
            let (cadena, consumido): (&[u8], usize) = match self.regla(entrada, pos)? {
                Some(r) => r,
                None => {
                    // Sin regla: el carácter pasa tal cual. `texto` es UTF-8 válido y `pos`
                    // cae siempre en frontera de carácter, así que `longitud_utf8` es exacta.
                    let n = longitud_utf8(entrada[pos]).min(entrada.len() - pos);
                    (&entrada[pos..pos + n], n)
                }
            };
            for &c in cadena {
                if c != b' ' {
                    if !en_palabra {
                        en_palabra = true;
                        if (self.prefijo_espacio && !espacio_puesto) || self.fusionar_espacios {
                            salida.extend_from_slice(&ESPACIO_ESCAPADO);
                            espacio_puesto = true;
                        }
                    }
                    salida.push(c);
                } else {
                    en_palabra = false;
                    if !self.fusionar_espacios {
                        salida.extend_from_slice(&ESPACIO_ESCAPADO);
                    }
                }
            }
            pos += consumido;
        }
        Ok(salida)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Sin tabla: solo cuentan las reglas de espaciado.
    fn sin_tabla(prefijo: bool, fusionar: bool) -> Normalizador {
        Normalizador::nuevo(&[], prefijo, fusionar).unwrap()
    }

    fn texto(b: Vec<u8>) -> String {
        String::from_utf8(b).unwrap()
    }

    #[test]
    fn fusionando_espacios_cada_palabra_lleva_su_marca() {
        let n = sin_tabla(true, true);
        assert_eq!(
            texto(n.normalizar("  hola   mundo  ").unwrap()),
            "▁hola▁mundo"
        );
        assert_eq!(texto(n.normalizar("").unwrap()), "");
        assert_eq!(texto(n.normalizar("   ").unwrap()), "");
    }

    #[test]
    fn sin_fusionar_cada_espacio_es_una_marca_y_el_prefijo_va_una_vez() {
        let n = sin_tabla(true, false);
        assert_eq!(texto(n.normalizar(" a  b").unwrap()), "▁▁a▁▁b");
        let sin_prefijo = sin_tabla(false, false);
        assert_eq!(texto(sin_prefijo.normalizar("a b").unwrap()), "a▁b");
    }

    #[test]
    fn los_caracteres_multibyte_pasan_intactos() {
        let n = sin_tabla(true, true);
        assert_eq!(texto(n.normalizar("ñandú 😀").unwrap()), "▁ñandú▁😀");
    }

    #[test]
    fn tabla_truncada_es_error() {
        assert!(Normalizador::nuevo(&[1, 2], true, true).is_err());
        // Cabecera que promete más bytes de los que hay.
        assert!(Normalizador::nuevo(&[0xff, 0, 0, 0, 1, 2], true, true).is_err());
    }

    #[test]
    fn longitudes_utf8_por_primer_byte() {
        assert_eq!(longitud_utf8(b'a'), 1);
        assert_eq!(longitud_utf8(0xc3), 2);
        assert_eq!(longitud_utf8(0xe2), 3);
        assert_eq!(longitud_utf8(0xf0), 4);
        assert_eq!(longitud_utf8(0x80), 1);
    }
}
