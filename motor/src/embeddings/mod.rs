//! Embeddings propios de Engram: inferencia de Qwen3-Embedding-0.6B (GGUF Q8_0) en Rust
//! sin dependencias de terceros. Porte de `src/qwen-embed.js` (y de lo que éste delega
//! en `node-llama-cpp`): preparación del texto, tokenización, red, pooling del último
//! token y normalización L2.
//!
//! - [`Embebedor`]: la puerta pública (carga el modelo y calcula vectores).
//! - [`tokenizador`], [`pretok`], [`unicode`]: BPE byte-level con el pre-tokenizador qwen2.
//! - [`red`]: la red Qwen3 sobre los núcleos de [`crate::inferencia`].
//! - [`proveedor`]: el embebedor de un proceso largo (carga perezosa, única y liberable).
//!
//! Criterios heredados de Node, reproducidos a propósito:
//! - La marca de fin (EOS) se añade siempre: sin ella el coseno contra los vectores ya
//!   guardados cae a 0,55. Por eso [`Embebedor::cargar`] rechaza un GGUF que no la declare
//!   (`add_eos_token`) en lugar de calcular vectores sin ella.
//! - Un texto vacío se rechaza.
//! - Un texto cuyo número de tokens (EOS incluido) NO es menor que el contexto se
//!   rechaza con [`ErrorEmbeddings::TextoExcedeContexto`]; nunca se trunca. El contexto
//!   por defecto es 4096 (`ENGRAM_QWEN_CTX` en Node: la lectura del entorno es cosa de
//!   quien construya las [`Opciones`], no de esta capa).
//! - La consulta lleva instrucción (`Instruct: {tarea}\nQuery:{texto}`) y el documento
//!   va crudo.

pub mod pretok;
pub mod proveedor;
pub mod red;
pub mod tokenizador;
pub mod unicode;
mod unicode_tablas;

use crate::error::{ErrorEmbeddings, ErrorModelo};
use crate::inferencia::gguf::Gguf;
use crate::inferencia::hilos::{con_cuadrilla, hilos_por_defecto, validar_hilos};
use crate::inferencia::no_soportado;
use crate::inferencia::nucleos::{Nucleos, Tope};
use red::Qwen3;
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use tokenizador::Tokenizador;

/// Dimensión nativa de Qwen3-Embedding-0.6B (encaja en `memories_vec FLOAT[1024]`).
pub const DIMENSION: usize = 1024;

/// Contexto por defecto (tokens), el mismo que `ENGRAM_QWEN_CTX` por defecto en Node:
/// unas ocho veces el texto más largo que Engram embebe en la práctica.
pub const CONTEXTO_POR_DEFECTO: usize = 4096;

/// Cota de bytes que puede ocupar UN token del vocabulario (los más largos son tiradas de
/// espacios o símbolos repetidos, muy por debajo de esto): con ella un texto que no puede caber en
/// el contexto se rechaza sin tokenizarlo. Cota holgada: deja pasar todo texto que pueda caber.
const MAX_BYTES_POR_TOKEN: usize = 256;

/// Instrucción por defecto de la consulta (formato oficial de Qwen3-Embedding; misma que
/// `DEFAULT_TASK` de `src/qwen-embed.js`).
pub const TAREA_CONSULTA: &str =
    "Given a web search query, retrieve relevant passages that answer the query";

/// Texto de una consulta con su instrucción: `Instruct: {tarea}\nQuery:{texto}`.
pub fn preparar_consulta(tarea: &str, texto: &str) -> String {
    format!("Instruct: {tarea}\nQuery:{texto}")
}

/// Opciones de carga del [`Embebedor`].
#[derive(Debug, Clone, Copy)]
pub struct Opciones {
    /// Hilos de cálculo por pasada (el que llama cuenta como uno). Con 1 no se crea
    /// ningún hilo.
    pub hilos: usize,
    /// Contexto en tokens: un texto con este número de tokens o más se rechaza. No puede
    /// superar el contexto de entrenamiento del modelo.
    pub contexto: usize,
    /// Techo de instrucciones del procesador; `Tope::Ninguno` usa las mejores. Existe
    /// para verificar el camino escalar y el de AVX2 en una máquina con AVX-VNNI.
    pub tope: Tope,
}

impl Default for Opciones {
    fn default() -> Self {
        Opciones {
            hilos: hilos_por_defecto(),
            contexto: CONTEXTO_POR_DEFECTO,
            tope: Tope::Ninguno,
        }
    }
}

/// Embebedor de Qwen3-Embedding: modelo y tokenizador cargados en memoria.
///
/// Es `Send + Sync` y se puede compartir entre hilos (`Arc<Embebedor>`). Las llamadas
/// concurrentes se SERIALIZAN (cada una usa los `hilos` de las opciones): repartir los
/// mismos núcleos entre varias pasadas a la vez no aceleraría nada y multiplicaría la
/// memoria de trabajo. El modelo se libera al soltar el valor.
pub struct Embebedor {
    tokenizador: Tokenizador,
    red: Qwen3,
    opciones: Opciones,
    /// Turno de cálculo: ver el comentario de la estructura.
    turno: Mutex<()>,
}

impl Embebedor {
    /// Carga el GGUF de `ruta` (Qwen3-Embedding, Q8_0).
    ///
    /// Falla con [`ErrorEmbeddings::Modelo`] ([`ErrorModelo::Inferencia`] si el fichero no
    /// se puede leer o está corrupto, `ModeloNoSoportado` si no es un Qwen3-Embedding que se
    /// sepa ejecutar, `OpcionInvalida` si los hilos o el contexto no tienen sentido).
    ///
    /// # Errors
    ///
    /// [`ErrorEmbeddings::Modelo`] si el fichero no se puede leer o está corrupto, no es un
    /// Qwen3-Embedding ejecutable o los hilos o el contexto no son válidos.
    pub fn cargar(ruta: &Path, opciones: Opciones) -> Result<Embebedor, ErrorEmbeddings> {
        validar_hilos(opciones.hilos)?;
        // Con menos de 2 tokens no cabe ni la marca de fin más un token.
        if opciones.contexto < 2 {
            return Err(ErrorModelo::opcion_invalida(format!(
                "el contexto debe ser al menos 2 (llegó {})",
                opciones.contexto
            ))
            .into());
        }
        let gguf = Gguf::abrir(ruta)?;
        let tokenizador = Tokenizador::desde_gguf(&gguf)?;
        // Causa raíz: el criterio «el EOS se añade siempre» (cabecera) dependía de que el GGUF
        // declarase `add_eos_token`; sin él se calculaban vectores sin marca de fin y el coseno
        // contra los guardados caía a 0,55 sin error alguno. Se rechaza al cargar.
        if !tokenizador.pone_eos() {
            return no_soportado(
                "el GGUF no declara `tokenizer.ggml.add_eos_token`: sin marca de fin los vectores no coinciden con los guardados",
            );
        }
        tokenizador.anotar_descartadas_en_proceso();
        let red = Qwen3::cargar(&gguf, Nucleos::detectar(opciones.tope))?;
        let entrenamiento = red.config().contexto_entrenamiento;
        // Pasado el contexto de entrenamiento RoPE no está validado: los vectores serían
        // de calidad desconocida y la atención crece con el cuadrado.
        if entrenamiento > 0 && opciones.contexto > entrenamiento {
            return Err(ErrorModelo::opcion_invalida(format!(
                "el contexto {} supera el de entrenamiento del modelo ({entrenamiento})",
                opciones.contexto
            ))
            .into());
        }
        if red.config().n_embd != DIMENSION {
            return no_soportado(format!(
                "el modelo produce {} dimensiones y Engram espera {DIMENSION}",
                red.config().n_embd
            ));
        }
        Ok(Embebedor {
            tokenizador,
            red,
            opciones,
            turno: Mutex::new(()),
        })
    }

    /// Dimensión de los vectores devueltos.
    pub fn dimension(&self) -> usize {
        self.red.config().n_embd
    }

    /// Opciones con las que se cargó.
    pub fn opciones(&self) -> Opciones {
        self.opciones
    }

    /// Nombre del nivel de instrucciones en uso (`escalar`, `avx2`, `avx-vnni`).
    pub fn nivel(&self) -> &'static str {
        self.red.nucleos().nombre()
    }

    /// Ids de token de `texto` tal como se le pasarían al modelo (marca de fin incluida).
    pub fn tokenizar(&self, texto: &str) -> Vec<u32> {
        self.tokenizador.tokenizar(texto)
    }

    /// Tokens que ocupa `texto` (marca de fin incluida): cuánto le queda al contexto.
    pub fn contar_tokens(&self, texto: &str) -> usize {
        self.tokenizador.tokenizar(texto).len()
    }

    /// Embebe `texto` como DOCUMENTO (crudo): vector de [`DIMENSION`] valores, norma 1.
    ///
    /// # Errors
    ///
    /// [`ErrorEmbeddings`] si el texto no cabe en el contexto o falla el cálculo.
    pub fn embeber(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        let mut lote = self.embeber_lote(&[texto])?;
        lote.pop().ok_or(ErrorEmbeddings::TextoVacio)
    }

    /// Embebe `texto` como CONSULTA: antepone la instrucción `tarea` (por defecto
    /// [`TAREA_CONSULTA`]). Usar `embeber` para una consulta degrada el recall de forma medible.
    ///
    /// # Errors
    ///
    /// [`ErrorEmbeddings`] si la consulta con su instrucción no cabe en el contexto o falla el
    /// cálculo.
    pub fn embeber_consulta(
        &self,
        texto: &str,
        tarea: Option<&str>,
    ) -> Result<Vec<f32>, ErrorEmbeddings> {
        // Node valida el texto ANTES de envolverlo: una consulta vacía es un error aunque
        // la instrucción no lo esté.
        if texto.is_empty() {
            return Err(ErrorEmbeddings::TextoVacio);
        }
        self.embeber(&preparar_consulta(tarea.unwrap_or(TAREA_CONSULTA), texto))
    }

    /// Embebe varios textos (documentos crudos) con UN solo equipo de hilos: se paga una
    /// vez la creación de hilos y el resultado de cada texto es el mismo que con `embeber`.
    ///
    /// Se valida y tokeniza TODO el lote antes de calcular nada: si un texto no cabe, falla
    /// sin haber gastado cálculo, igual que Node falla el lote entero.
    ///
    /// # Errors
    ///
    /// [`ErrorEmbeddings`] si algún texto no cabe en el contexto (el lote entero falla antes de
    /// calcular) o falla el cálculo.
    pub fn embeber_lote(&self, textos: &[&str]) -> Result<Vec<Vec<f32>>, ErrorEmbeddings> {
        let mut ids = Vec::with_capacity(textos.len());
        for texto in textos {
            if texto.is_empty() {
                return Err(ErrorEmbeddings::TextoVacio);
            }
            // Ningún token del vocabulario real pasa de `MAX_BYTES_POR_TOKEN` bytes: un texto mayor
            // que `contexto * MAX_BYTES_POR_TOKEN` no cabe y no se tokeniza entero para saberlo.
            let maximo = self.opciones.contexto.saturating_mul(MAX_BYTES_POR_TOKEN);
            if texto.len() > maximo {
                return Err(ErrorEmbeddings::TextoDemasiadoLargo {
                    bytes: texto.len(),
                    maximo,
                });
            }
            let tokens = self.tokenizador.tokenizar(texto);
            if tokens.len() >= self.opciones.contexto {
                return Err(ErrorEmbeddings::TextoExcedeContexto {
                    tokens: tokens.len(),
                    contexto: self.opciones.contexto,
                });
            }
            ids.push(tokens);
        }
        // Un turno envenenado (pánico de otro hilo durante el cálculo) no deja datos
        // inconsistentes: el candado no protege estado, solo ordena el acceso.
        let _turno = self.turno.lock().unwrap_or_else(PoisonError::into_inner);
        con_cuadrilla(self.opciones.hilos, |cuad| {
            ids.iter().map(|t| self.red.embeber(cuad, t)).collect()
        })
    }
}
