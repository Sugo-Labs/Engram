//! Errores de la inferencia y de los modelos (embebedor y reranker).
//!
//! Familia propia porque `ErrorModelo` es lo común que ambos modelos envuelven junto a lo
//! específico suyo, y todos se convierten entre sí por `From`. La GPU vive en `gpu`.

use std::fmt;
use std::path::PathBuf;

use super::gpu::ErrorGpu;

/// Fallo de la capa de inferencia común (lector GGUF, tensores, hilos).
///
/// Por qué guarda texto y no `io::Error`: igual que el resto de errores del motor,
/// debe poder clonarse y compararse en pruebas. Las variantes separan lo que el
/// llamador puede distinguir: un fichero ilegible (reintentable, p. ej. tras una
/// descarga a medias) de un modelo corrupto o distinto del esperado (no lo arregla
/// reintentar).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorInferencia {
    /// No se pudo leer el fichero del modelo.
    Lectura {
        /// Ruta del fichero del modelo.
        ruta: PathBuf,
        /// Texto del sistema operativo (solo para mostrar).
        detalle: String,
    },
    /// El fichero del modelo no existe (nunca se descargó o se borró). Variante propia y no un
    /// `Lectura` con el texto del sistema: quien lo muestra puede decir QUÉ hacer (descargarlo),
    /// que un «os error 2» no sugiere a nadie.
    ModeloAusente {
        /// Ruta donde se esperaba el modelo.
        ruta: PathBuf,
    },
    /// El GGUF está truncado, corrupto o usa algo que el lector no entiende.
    Formato {
        /// Qué parte del GGUF no cuadra.
        detalle: String,
    },
    /// El modelo no trae un tensor que la arquitectura exige.
    TensorAusente {
        /// Nombre del tensor que falta.
        nombre: String,
    },
    /// El tensor existe pero con otro tipo o forma de los esperados.
    TensorInesperado {
        /// Nombre del tensor.
        nombre: String,
        /// Qué se esperaba y qué había.
        detalle: String,
    },
    /// Un hilo ayudante terminó antes de tiempo (un fallo interno, nunca un dato del usuario).
    HiloCaido,
    /// Una pasada no dejó la matriz que la siguiente etapa exige (un fallo interno de cálculo,
    /// nunca un dato del usuario). Variante propia y no `HiloCaido`: ningún hilo murió, y el
    /// mensaje mandaría a buscar un pánico que no ha ocurrido.
    SalidaAusente,
}

impl fmt::Display for ErrorInferencia {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorInferencia::Lectura { ruta, detalle } => {
                write!(
                    f,
                    "no se pudo leer el modelo {}: {}",
                    ruta.display(),
                    detalle
                )
            }
            ErrorInferencia::ModeloAusente { ruta } => write!(
                f,
                "no se pudo leer el modelo {}: el fichero no existe",
                ruta.display()
            ),
            ErrorInferencia::Formato { detalle } => write!(f, "GGUF no válido: {detalle}"),
            ErrorInferencia::TensorAusente { nombre } => {
                write!(f, "al modelo le falta el tensor {nombre}")
            }
            ErrorInferencia::TensorInesperado { nombre, detalle } => {
                write!(f, "tensor {nombre} inesperado: {detalle}")
            }
            ErrorInferencia::HiloCaido => {
                write!(f, "un hilo de cálculo terminó de forma inesperada")
            }
            ErrorInferencia::SalidaAusente => {
                write!(f, "una pasada de cálculo no dejó la salida esperada")
            }
        }
    }
}

impl std::error::Error for ErrorInferencia {}

/// Fallo común de un modelo de inferencia (embebedor y reranker): carga, opciones y lo que
/// solo puede fallar por un modelo corrupto.
///
/// Por qué un enum común y no los mismos cuatro casos repetidos en cada modelo: `Qwen3` y
/// `Bert` cargan el mismo GGUF con el mismo lector y rechazan lo mismo (otra arquitectura,
/// hilos fuera de rango, un token fuera del vocabulario). Cada modelo lo envuelve en su
/// propio error junto a lo específico suyo (ver [`ErrorEmbeddings`], [`ErrorReranker`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorModelo {
    /// Fallo de la capa de inferencia (lectura del GGUF, tensores, hilos).
    Inferencia(ErrorInferencia),
    /// El GGUF es válido pero no es un modelo que este motor sepa ejecutar.
    ModeloNoSoportado {
        /// Qué arquitectura o variante no está soportada.
        detalle: String,
    },
    /// Una opción de carga fuera de rango (hilos, contexto).
    OpcionInvalida {
        /// Qué opción y qué valor.
        detalle: String,
    },
    /// Un identificador de token fuera del vocabulario (solo un modelo corrupto lo produce).
    TokenFueraDeVocabulario {
        /// Identificador encontrado.
        id: u32,
        /// Tamaño del vocabulario.
        vocabulario: usize,
    },
    /// Otra petición está cargando el modelo y la carga no terminó dentro de la espera máxima
    /// (`inferencia::carga_unica`): quien espera no se queda colgado para siempre.
    CargaSinTerminar {
        /// Segundos esperados antes de rendirse.
        segundos: u64,
    },
}

impl ErrorModelo {
    /// Un modelo que el motor no sabe ejecutar, con el motivo.
    pub fn no_soportado(detalle: impl Into<String>) -> ErrorModelo {
        ErrorModelo::ModeloNoSoportado {
            detalle: detalle.into(),
        }
    }

    /// Una opción de carga fuera de rango, con el motivo.
    pub fn opcion_invalida(detalle: impl Into<String>) -> ErrorModelo {
        ErrorModelo::OpcionInvalida {
            detalle: detalle.into(),
        }
    }
}

impl fmt::Display for ErrorModelo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorModelo::Inferencia(e) => write!(f, "{e}"),
            ErrorModelo::ModeloNoSoportado { detalle } => {
                write!(f, "modelo no soportado: {detalle}")
            }
            ErrorModelo::OpcionInvalida { detalle } => write!(f, "opción inválida: {detalle}"),
            ErrorModelo::TokenFueraDeVocabulario { id, vocabulario } => {
                write!(f, "token {id} fuera del vocabulario de {vocabulario}")
            }
            ErrorModelo::CargaSinTerminar { segundos } => write!(
                f,
                "la carga del modelo que hace otra petición no terminó en {segundos} s"
            ),
        }
    }
}

impl std::error::Error for ErrorModelo {}

impl From<ErrorInferencia> for ErrorModelo {
    fn from(e: ErrorInferencia) -> Self {
        ErrorModelo::Inferencia(e)
    }
}

/// Fallo del embebedor (carga del modelo y cálculo de vectores).
///
/// `TextoExcedeContexto` reproduce el criterio de `node-llama-cpp`
/// (`getEmbeddingFor`): un texto cuyo número de tokens, marca de fin incluida, no es
/// menor que el contexto se RECHAZA; no se trunca, porque un vector calculado sobre
/// medio texto sería un recuerdo indexado con un significado que no es el suyo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorEmbeddings {
    /// Fallo común de modelo: carga, opciones, GGUF, vocabulario.
    Modelo(ErrorModelo),
    /// Texto vacío (Node también lo rechaza: no hay vector que calcular).
    TextoVacio,
    /// El texto, ya tokenizado, no cabe en el contexto configurado.
    TextoExcedeContexto {
        /// Tokens del texto.
        tokens: usize,
        /// Tamaño del contexto configurado.
        contexto: usize,
    },
    /// El texto, en bytes, supera lo que cabría en el contexto aun con los tokens más largos del
    /// vocabulario: se rechaza ANTES de tokenizarlo (tokenizar un texto gigante cuesta memoria y
    /// tiempo que el contexto va a descartar de todos modos).
    TextoDemasiadoLargo {
        /// Bytes del texto.
        bytes: usize,
        /// Máximo de bytes admitido con el contexto configurado.
        maximo: usize,
    },
    /// El vector calculado trae un componente no finito (NaN o infinito): un modelo con pesos
    /// corruptos o un desbordamiento. Se rechaza en vez de guardar un vector que envenena el KNN.
    VectorNoFinito,
    /// No hay embebedor enchufado (el demonio aún no carga el modelo): las herramientas que
    /// escriben vectores fallan con este error claro en vez de escribir a medias.
    NoDisponible,
}

impl fmt::Display for ErrorEmbeddings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            // Causa raíz: con el modelo sin descargar (instalación sin red, preparación cortada)
            // `remember` y `recall` mostraban solo «os error 2». El embebedor es el modelo que
            // `engram preparar` baja, así que el remedio se dice aquí, en el dueño del error del
            // embebedor, y no en cada herramienta (el reranker, que se baja aparte, no lo lleva).
            ErrorEmbeddings::Modelo(e @ ErrorModelo::Inferencia(ErrorInferencia::ModeloAusente { .. })) => {
                write!(
                    f,
                    "{e}. El modelo de embeddings no está descargado: ejecuta `engram preparar` para bajarlo"
                )
            }
            ErrorEmbeddings::Modelo(e) => write!(f, "{e}"),
            ErrorEmbeddings::TextoVacio => write!(f, "el texto a embeber está vacío"),
            ErrorEmbeddings::TextoExcedeContexto { tokens, contexto } => write!(
                f,
                "el texto ocupa {tokens} tokens y no cabe en el contexto de {contexto} (debe ser menor)"
            ),
            ErrorEmbeddings::TextoDemasiadoLargo { bytes, maximo } => write!(
                f,
                "el texto ocupa {bytes} bytes y el máximo admitido con el contexto configurado es {maximo}"
            ),
            ErrorEmbeddings::VectorNoFinito => {
                write!(f, "el embebedor devolvió un vector con valores no finitos")
            }
            ErrorEmbeddings::NoDisponible => write!(
                f,
                "embebedor no disponible: este proceso no tiene cargado el modelo de embeddings"
            ),
        }
    }
}

impl std::error::Error for ErrorEmbeddings {}

impl From<ErrorModelo> for ErrorEmbeddings {
    fn from(e: ErrorModelo) -> Self {
        ErrorEmbeddings::Modelo(e)
    }
}

impl From<ErrorInferencia> for ErrorEmbeddings {
    fn from(e: ErrorInferencia) -> Self {
        ErrorEmbeddings::Modelo(ErrorModelo::Inferencia(e))
    }
}

/// Fallo del reranker (cross-encoder bge-reranker-v2-m3).
///
/// Como `ErrorEmbeddings`, un lote que no cabe NO se trunca en silencio: puntuar un
/// documento recortado daría una probabilidad de relevancia que no es la del texto
/// completo. Se rechaza el lote entero, como hace Node (`rankAll` lanza si ALGÚN
/// documento no cabe), y quien llama decide si degrada a no reordenar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorReranker {
    /// Fallo común de modelo: carga, opciones, GGUF, vocabulario.
    Modelo(ErrorModelo),
    /// La pareja consulta-documento, ya tokenizada y con sus símbolos especiales, no cabe
    /// en el contexto configurado. `documento` es el índice del documento que más ocupa.
    ParejaExcedeContexto {
        /// Índice del documento que más ocupa.
        documento: usize,
        /// Tokens de la pareja.
        tokens: usize,
        /// Tamaño del contexto configurado.
        contexto: usize,
    },
    /// La tabla de normalización precompilada del GGUF está corrupta (índice fuera de
    /// límites o cadena sin terminar): llama.cpp aborta la tokenización en ese caso.
    TablaDeNormalizacionCorrupta {
        /// Qué índice o cadena está mal.
        detalle: String,
    },
    /// Las puntuaciones que llegan a la reordenación del recall no son una por cada
    /// candidato del tramo de precisión (`applyRerank` de Node lanza en este caso).
    PuntuacionesNoCuadran {
        /// Puntuaciones esperadas (una por candidato).
        esperadas: usize,
        /// Puntuaciones recibidas.
        recibidas: usize,
    },
    /// Una puntuación no es un número finito: con ella el orden no estaría definido.
    PuntuacionNoFinita {
        /// Índice de la puntuación no finita.
        indice: usize,
    },
    /// La constante de la fusión por rango debe ser al menos 1.
    ConstanteRrfInvalida,
    /// En el procesador no caben en el presupuesto los documentos mínimos (política G-1):
    /// el recall ordena por similitud. `caben` es cuántos cabían; `presupuesto_ms` 0 es «no
    /// reordenar nunca en el procesador».
    SinPresupuestoEnProcesador {
        /// Documentos mínimos que debían caber.
        caben: usize,
        /// Presupuesto de tiempo en ms (0: no reordenar nunca en el procesador).
        presupuesto_ms: u64,
    },
    /// Fallo de la vía GPU de la red (carga o pasada). Quien elige la vía decide si cae al
    /// procesador y si la GPU queda averiada (`ErrorGpu::pegajoso`, G-7).
    Gpu(ErrorGpu),
    /// Este proceso no tiene cargado el reranker (el demonio sin modelos enchufados): el recall
    /// degrada al orden denso con su aviso, como Node cuando la carga del GGUF falla.
    NoDisponible,
}

impl fmt::Display for ErrorReranker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ErrorReranker::Modelo(e) => write!(f, "{e}"),
            ErrorReranker::ParejaExcedeContexto {
                documento,
                tokens,
                contexto,
            } => write!(
                f,
                "la pareja con el documento {documento} ocupa {tokens} tokens y no cabe en el contexto de {contexto} (debe ser menor)"
            ),
            ErrorReranker::TablaDeNormalizacionCorrupta { detalle } => {
                write!(f, "tabla de normalización corrupta: {detalle}")
            }
            ErrorReranker::PuntuacionesNoCuadran {
                esperadas,
                recibidas,
            } => write!(
                f,
                "puntuaciones={recibidas} no cuadran con el tramo={esperadas}"
            ),
            ErrorReranker::PuntuacionNoFinita { indice } => {
                write!(f, "la puntuación {indice} no es un número finito")
            }
            ErrorReranker::ConstanteRrfInvalida => {
                write!(f, "la constante de la fusión por rango debe ser al menos 1")
            }
            ErrorReranker::SinPresupuestoEnProcesador {
                presupuesto_ms: 0, ..
            } => write!(
                f,
                "ENGRAM_RERANK_CPU_MS=0: sin GPU no se reordena en el procesador; orden por similitud"
            ),
            ErrorReranker::Gpu(e) => write!(f, "GPU: {e}"),
            ErrorReranker::NoDisponible => write!(
                f,
                "reranker no disponible: este proceso no tiene cargado el modelo del reranker"
            ),
            ErrorReranker::SinPresupuestoEnProcesador {
                caben,
                presupuesto_ms,
            } => write!(
                f,
                "en el procesador solo caben {caben} documentos en {presupuesto_ms} ms (ENGRAM_RERANK_CPU_MS) y hacen falta {}; orden por similitud",
                crate::inferencia::dispositivo::DOCUMENTOS_MINIMOS_PROCESADOR
            ),
        }
    }
}

impl std::error::Error for ErrorReranker {}

impl From<ErrorModelo> for ErrorReranker {
    fn from(e: ErrorModelo) -> Self {
        ErrorReranker::Modelo(e)
    }
}

impl From<ErrorGpu> for ErrorReranker {
    fn from(e: ErrorGpu) -> Self {
        ErrorReranker::Gpu(e)
    }
}

impl From<ErrorInferencia> for ErrorReranker {
    fn from(e: ErrorInferencia) -> Self {
        ErrorReranker::Modelo(ErrorModelo::Inferencia(e))
    }
}
