//! Inferencia propia de modelos GGUF: lo común a cualquier modelo (embeddings y
//! reranker). Sin dependencias de terceros: solo `std` (más `std::arch` para
//! las instrucciones vectoriales, detectadas en ejecución).
//!
//! Un módulo por cometido:
//! - [`carga_unica`]: carga perezosa ÚNICA de un modelo compartida entre hilos (`memoizeInFlight`).
//! - [`gguf`]: lector del formato (metadatos, tabla de tensores, vistas sobre los pesos).
//! - [`cuantizacion`]: f16, bloques Q8_0 y cuantización de activaciones.
//! - [`dispositivo`]: política pura de dispositivo (preferencia del entorno y elección sobre un
//!   sondeo de GPU entregado como dato).
//! - [`gpu`]: GPU NVIDIA; hoy la generación de PTX (emisor genérico y núcleos como texto), la
//!   carga en marcha del controlador, el sondeo de las gráficas y el envoltorio seguro de su
//!   API (contexto, módulos, búferes de vídeo y lanzamientos).
//! - [`nucleos`]: productos escalares y filas × tokens con despacho en ejecución
//!   (AVX2 / AVX-VNNI en x86-64, camino escalar correcto en cualquier plataforma) y
//!   cuantización de activaciones.
//! - [`hilos`]: cuadrilla de hilos con solo `std`: reparto dinámico de unidades, espera
//!   girando-y-durmiendo y escritura concurrente de resultados por bloques con candado.
//! - [`matriz`]: matrices Q8_0 y F32 y producto matriz × activaciones repartido en unidades
//!   de bloque de filas por tesela de tokens (con sesgo y activaciones fusionadas: SwiGLU,
//!   GELU).
//! - [`atencion`]: atención por cabezas con GQA, causal o sin máscara, de varias secuencias a
//!   la vez, repartida en hilos.
//! - [`operaciones`]: operaciones elementales (RMSNorm, LayerNorm, SiLU, GELU).
//! - [`matematicas`]: `exp`, `tanh`, `sin`, `cos`, `powf` y `ln` propios y deterministas (los
//!   mismos bits en cualquier sistema, a diferencia de los de `std`; decisión D-43).
//!
//! `unsafe`: solo en `nucleos/x86.rs` (cargas y almacenes de registros vectoriales) y en la
//! frontera de `nucleos/mod.rs` que llama a esas variantes tras detectar el procesador, en
//! `hilos.rs` (un único borrado de plazo para que los trabajos presten datos del llamante, con su
//! argumento de solidez junto al código) y en `gpu/carga.rs` y `gpu/controlador/` (la FFI con el
//! controlador NVIDIA, ver [`gpu`]).
//!
//! Por qué la numérica calca la de ggml (activaciones cuantizadas a Q8_0 antes de cada
//! producto, sumas enteras por bloque, mismo orden de reducción): es lo que da vectores
//! prácticamente idénticos a los de llama.cpp, que son los que ya guarda el corpus.

pub use crate::error::{ErrorInferencia, ErrorModelo};

/// Un GGUF corrupto u hostil, como resultado de cualquier error que lo envuelva: ÚNICO dueño del
/// rechazo «este GGUF no es válido» (`GGUF no válido: ...`) para el lector, los tokenizadores y los
/// cargadores de red. Distinto de [`no_soportado`]: aquel es un modelo legítimo que no sabemos
/// ejecutar; este es un fichero que no puede ser un modelo.
///
/// # Errors
///
/// Siempre: devuelve [`ErrorInferencia::Formato`] (convertido a `E`) con `detalle`.
pub fn gguf_no_valido<T, E: From<ErrorInferencia>>(detalle: impl Into<String>) -> Result<T, E> {
    Err(ErrorInferencia::Formato {
        detalle: detalle.into(),
    }
    .into())
}

/// Tope de capas (`block_count`) que se admite al cargar un modelo. El Qwen3-Embedding real tiene
/// 28 y los mayores del mercado no llegan a 100: pasar de esto solo lo hace un fichero corrupto.
pub const MAX_CAPAS: usize = 512;

/// Valida el número de capas leído del GGUF ANTES de reservar o recorrer nada con él: un dato del
/// fichero sin acotar pedía una reserva enorme (`with_capacity`) y abortaba el proceso.
///
/// # Errors
/// [`ErrorInferencia::Formato`] si es 0 o pasa de [`MAX_CAPAS`].
pub fn validar_capas(n_capas: usize) -> Result<(), ErrorInferencia> {
    if n_capas == 0 || n_capas > MAX_CAPAS {
        return gguf_no_valido(format!("block_count={n_capas} fuera de 1..={MAX_CAPAS}"));
    }
    Ok(())
}

/// Un modelo que el motor no sabe ejecutar, como resultado de cualquier error que lo
/// envuelva (`ErrorEmbeddings`, `ErrorReranker`): el rechazo de arquitecturas, formas y
/// vocabularios que comparten los cargadores de todos los modelos, en un solo sitio.
///
/// # Errors
///
/// Siempre: devuelve [`ErrorModelo`] de modelo no soportado (convertido a `E`) con `detalle`.
pub fn no_soportado<T, E: From<ErrorModelo>>(detalle: impl Into<String>) -> Result<T, E> {
    Err(ErrorModelo::no_soportado(detalle).into())
}

pub mod atencion;
pub mod carga_unica;
pub mod cuantizacion;
pub mod dispositivo;
pub mod gguf;
pub mod gpu;
pub mod hilos;
pub mod matematicas;
pub mod matriz;
pub mod nucleos;
pub mod operaciones;
#[cfg(test)]
pub(crate) mod pruebas_gguf;
