//! Red codificadora tipo BERT/XLM-RoBERTa (bge-reranker-v2-m3) con cabezal de
//! clasificación: de los ids de una pareja consulta-documento a la puntuación de
//! relevancia en [0, 1].
//!
//! Grafo calcado de llama.cpp (`src/models/bert.cpp` y `build_pooling` con pooling RANK)
//! y de la numérica de ggml-cpu:
//! - embeddings = token + tipo (siempre el 0, «frase A») + posición absoluta, y LayerNorm;
//! - capas POST-norma: atención SIN máscara (cada token ve a todos), suma del residuo y
//!   LayerNorm; red de avance con GELU, suma del residuo y LayerNorm;
//! - activaciones cuantizadas a Q8_0 antes de cada producto con pesos Q8_0 y sesgos
//!   sumados en f32 después, como ggml;
//! - en la última capa solo se propaga la fila del primer token (`inp_out_ids` de
//!   llama.cpp): el pooling usa solo el CLS y las consultas de atención son
//!   independientes, así que es exacto y ahorra casi una capa entera;
//! - cabezal: `tanh(W·cls + b)`, proyección a un escalar y sigmoide. La sigmoide NO la
//!   aplica llama.cpp para esta arquitectura: la aplica node-llama-cpp (`logitToSigmoid`),
//!   y por eso va aquí, en f64 como en JavaScript.
//!
//! Troceado por responsabilidad: aquí el modelo y su puerta de puntuación (por pasadas y por
//! vía); `carga` lee el GGUF; `extremos` es la entrada y la cabeza, comunes a las dos vías;
//! `secuencia` es la secuencia de capas, genérica y escrita una vez (rasgo `Capas`);
//! `procesador` es la vía del procesador. La vía GPU vive fuera, en `reranker::red_gpu`.

use super::red_gpu::RedGpu;
use crate::error::{ErrorGpu, ErrorInferencia, ErrorReranker};
use crate::inferencia::atencion::Geometria;
use crate::inferencia::hilos::Cuadrilla;
use crate::inferencia::matematicas::exp_f64;
use crate::inferencia::matriz::{MatF32, MatQ8};
use crate::inferencia::nucleos::Nucleos;
use procesador::CapasProcesador;
use secuencia::capas;
pub(super) use secuencia::secuencias_atencion;
pub(crate) use secuencia::Capas;

mod carga;
mod extremos;
mod procesador;
mod secuencia;

/// Tokens por pasada al puntuar un lote de parejas (ver [`Bert::puntuar_lote`]).
///
/// Por qué 1024: una pareja típica de Engram ocupa 50-300 tokens, de modo que una pasada
/// reúne varias y cada capa lineal lee sus pesos una vez para todas. Más tokens por pasada
/// no ahorran lecturas de pesos que ya son marginales y sí agrandan los búferes de trabajo
/// (1024 tokens son ~16 MB en la red de avance). Una pareja más larga va sola.
const FILAS_POR_PASADA: usize = 1024;

/// Filas por unidad de trabajo en las operaciones fila a fila (normas, residuos,
/// redondeos): suficientes para que el coste de reclamar la unidad sea despreciable
/// (16 filas de 1024 valores son decenas de microsegundos) y pocas para repartirlas bien.
const FILAS_POR_UNIDAD: usize = 16;

/// Hiperparámetros leídos del GGUF (`bert.*`).
#[derive(Debug, Clone, Copy)]
pub struct Config {
    /// Ancho del modelo.
    pub n_embd: usize,
    /// Número de capas.
    pub n_capas: usize,
    /// Cabezas de atención.
    pub n_cab: usize,
    /// Ancho de la red de avance.
    pub n_ff: usize,
    /// Tamaño del vocabulario.
    pub n_vocab: usize,
    /// Posiciones que admite la tabla de posiciones absolutas (= contexto de entrenamiento).
    pub n_posiciones: usize,
    /// Épsilon de las LayerNorm.
    pub eps: f32,
}

impl Config {
    /// Geometría de la atención (sin GQA): la misma para las dos vías.
    pub(super) fn geometria(&self) -> Geometria {
        Geometria {
            n_cab: self.n_cab,
            n_cab_kv: self.n_cab,
            d_cab: self.n_embd / self.n_cab,
        }
    }
}

/// Pareja peso + sesgo de una LayerNorm. Visible para la vía GPU (`red_gpu`), que sube los
/// mismos pesos.
pub(super) struct Norma {
    pub(super) peso: Vec<f32>,
    pub(super) sesgo: Vec<f32>,
}

/// Pesos de una capa (visibles para la vía GPU, que los reempaqueta y sube).
pub(super) struct Capa {
    pub(super) wq: MatQ8,
    pub(super) bq: Vec<f32>,
    pub(super) wk: MatQ8,
    pub(super) bk: Vec<f32>,
    pub(super) wv: MatQ8,
    pub(super) bv: Vec<f32>,
    pub(super) wo: MatQ8,
    pub(super) bo: Vec<f32>,
    pub(super) norma_atencion: Norma,
    pub(super) arriba: MatQ8,
    pub(super) b_arriba: Vec<f32>,
    pub(super) abajo: MatQ8,
    pub(super) b_abajo: Vec<f32>,
    pub(super) norma_salida: Norma,
}

/// Dónde corren la norma de entrada y las capas (§7.3 de la especificación de la GPU). La entrada
/// y la cabeza son siempre del procesador, el mismo código para las dos vías.
enum Motor {
    Procesador,
    /// En caja: la vía GPU guarda pesos, núcleos y búferes, y no debe agrandar el caso común.
    Gpu(Box<RedGpu>),
}

/// Por qué vía se puntúa un lote. La decide quien conoce el estado del dispositivo (el
/// [`crate::reranker::Reranker`], con `dispositivo::Eleccion::vigente`); el modelo solo la ejecuta.
/// Un modelo con las capas en la GPU puede puntuar en el procesador (la caída G-7 y la
/// calibración G-1), pero no al revés.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    /// Procesador.
    Procesador,
    /// Gráfica.
    Gpu,
}

/// Modelo listo para puntuar. Los pesos Q8_0 son vistas del búfer compartido del GGUF.
pub struct Bert {
    cfg: Config,
    embd: MatQ8,
    posiciones: MatF32,
    tipo: Vec<f32>,
    pub(super) norma_embd: Norma,
    pub(super) capas: Vec<Capa>,
    cabezal: MatQ8,
    b_cabezal: Vec<f32>,
    salida: Vec<f32>,
    b_salida: f32,
    nucleos: Nucleos,
    motor: Motor,
}

impl Bert {
    /// Pasa las capas a la GPU con los pesos ya subidos en `red` (de [`RedGpu::subir`] sobre
    /// este mismo modelo). Desde aquí cada pasada usa el tope de filas de la GPU.
    pub fn usar_gpu(&mut self, red: RedGpu) {
        self.motor = Motor::Gpu(Box::new(red));
    }

    /// La vía GPU en uso, si la hay.
    pub fn gpu(&self) -> Option<&RedGpu> {
        match &self.motor {
            Motor::Procesador => None,
            Motor::Gpu(red) => Some(red),
        }
    }

    /// La red de la GPU para `via` (`None` en el procesador).
    ///
    /// # Errors
    ///
    /// [`ErrorReranker::Gpu`] si se pide la GPU y el modelo no tiene las capas en ella: un error
    /// de quien elige la vía, que se dice y no se tapa calculando en el procesador.
    fn red_en(&self, via: Via) -> Result<Option<&RedGpu>, ErrorReranker> {
        match (via, &self.motor) {
            (Via::Procesador, _) => Ok(None),
            (Via::Gpu, Motor::Gpu(red)) => Ok(Some(red)),
            (Via::Gpu, Motor::Procesador) => Err(ErrorReranker::Gpu(ErrorGpu::uso(
                "se pidió puntuar en la GPU y el modelo no tiene las capas en ella",
            ))),
        }
    }

    /// Hiperparámetros del modelo.
    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// Nivel de instrucciones que usan los núcleos.
    pub fn nucleos(&self) -> Nucleos {
        self.nucleos
    }

    /// Puntuación de relevancia (probabilidad en [0, 1]) de una entrada ya tokenizada, con
    /// sus símbolos especiales: el caso de una sola pareja de [`Bert::puntuar_lote`].
    ///
    /// # Errors
    ///
    /// [`ErrorReranker`] si la entrada no es válida (vacía, mayor que el contexto o con ids fuera
    /// del vocabulario) o falla el cálculo.
    pub fn puntuar(
        &self,
        cuad: &Cuadrilla,
        toks: &[u32],
        lote: usize,
        via: Via,
    ) -> Result<f32, ErrorReranker> {
        let puntos = self.puntuar_lote(cuad, &[toks], lote, via)?;
        puntos.first().copied().ok_or_else(|| {
            ErrorReranker::from(ErrorInferencia::Formato {
                detalle: "lote sin resultado".into(),
            })
        })
    }

    /// Puntúa varias parejas ya tokenizadas (con sus símbolos especiales) en el mismo orden.
    /// La cuadrilla la pone quien llama para reutilizar los mismos hilos entre lotes.
    ///
    /// Las parejas se agrupan en pasadas de hasta `FILAS_POR_PASADA` tokens (por la `via`
    /// GPU, las que cupieron en su memoria) y las capas
    /// lineales (q, k, v, salida de la atención y red de avance, el 90 % del cálculo) se
    /// aplican a las filas de TODAS las parejas de la pasada a la vez: cada capa lee sus
    /// pesos una vez por pasada y no una vez por pareja, hay trabajo de sobra para todos
    /// los hilos aunque cada pareja sea corta, y se sincroniza una vez por capa en lugar de
    /// una por pareja. La atención sigue siendo por pareja (ningún token ve a los de otra),
    /// sin rellenos. Cada fila se calcula con las mismas operaciones que si estuviera sola,
    /// así que el resultado es idéntico bit a bit al de puntuar las parejas una a una.
    ///
    /// `lote` reproduce el troceo de node-llama-cpp: su contexto de ranking tiene
    /// `batchSize = 512` y evalúa la entrada en tramos de ese tamaño. Un encoder no
    /// tiene caché, así que cada tramo solo ve sus propios tokens, y la puntuación sale
    /// del ÚLTIMO tramo, con las posiciones que le tocan y su primer token haciendo de
    /// CLS (llama.cpp elige el de menor posición del lote). Para entradas de más de
    /// `lote` tokens Node no puntúa, pues, la pareja entera: el resultado difiere del
    /// del modelo con la secuencia completa (medido: 0,0006 en Node frente a 0,48
    /// completo con 800 tokens). Con `lote == 0` se evalúa siempre la secuencia entera.
    ///
    /// # Errors
    ///
    /// [`ErrorReranker`] si alguna entrada no es válida (vacía, mayor que el contexto o con ids
    /// fuera del vocabulario) o falla el cálculo en el procesador o la GPU.
    pub fn puntuar_lote(
        &self,
        cuad: &Cuadrilla,
        entradas: &[&[u32]],
        lote: usize,
        via: Via,
    ) -> Result<Vec<f32>, ErrorReranker> {
        let mut puntos = Vec::with_capacity(entradas.len());
        let tope = self
            .red_en(via)?
            .map_or(FILAS_POR_PASADA, RedGpu::filas_por_pasada);
        let mut desde = 0;
        while desde < entradas.len() {
            let (mut hasta, mut filas) = (desde, 0);
            // Al menos una pareja por pasada, aunque ella sola pase del tope.
            while let Some(e) = entradas.get(hasta) {
                let largo = e.len() - inicio_de_tramo(e.len(), lote).min(e.len());
                if hasta > desde && filas + largo > tope {
                    break;
                }
                filas += largo;
                hasta += 1;
            }
            puntos.extend(self.puntuar_pasada(cuad, &entradas[desde..hasta], lote, via)?);
            desde = hasta;
        }
        Ok(puntos)
    }

    /// Una pasada completa sobre un grupo de parejas (ver [`Bert::puntuar_lote`]).
    fn puntuar_pasada(
        &self,
        cuad: &Cuadrilla,
        entradas: &[&[u32]],
        lote: usize,
        via: Via,
    ) -> Result<Vec<f32>, ErrorReranker> {
        let logits = self.logits_pasada(cuad, entradas, lote, via)?;
        Ok(logits.into_iter().map(sigmoide).collect())
    }

    /// Logits de una pasada: entrada común, capas en la vía en uso y cabeza común, sin la
    /// sigmoide (las pruebas de la vía GPU comparan aquí, antes de que la sigmoide sature).
    fn logits_pasada(
        &self,
        cuad: &Cuadrilla,
        entradas: &[&[u32]],
        lote: usize,
        via: Via,
    ) -> Result<Vec<f32>, ErrorReranker> {
        let red = self.red_en(via)?;
        let (parejas, filas) = self.parejas(entradas, lote)?;
        let x = self.entrada(cuad, &parejas, filas)?;
        let n_capas = self.cfg.n_capas;
        // El único punto en que se ejecuta la vía: un `match` por pasada (plano en ejecución).
        let cls = match red {
            None => capas(&CapasProcesador { bert: self, cuad }, x, &parejas, n_capas)?,
            Some(red) => capas(&red.capas(), x, &parejas, n_capas)?,
        };
        self.logits(cuad, &cls)
    }

    /// Cada pareja como secuencia de la pasada: posición de su primer token (tras el troceo de
    /// `lote`), sus tokens y su primera fila en el bloque de activaciones; y el total de filas.
    fn parejas<'e>(
        &self,
        entradas: &[&'e [u32]],
        lote: usize,
    ) -> Result<(Vec<Pareja<'e>>, usize), ErrorReranker> {
        let c = &self.cfg;
        let mut parejas = Vec::with_capacity(entradas.len());
        let mut filas = 0;
        for e in entradas {
            let inicio = inicio_de_tramo(e.len(), lote);
            let toks = &e[inicio.min(e.len())..];
            if toks.is_empty() || inicio + toks.len() > c.n_posiciones {
                return Err(ErrorInferencia::Formato {
                    detalle: format!(
                        "entrada de {} tokens desde la posición {inicio}: debe haber entre 1 y {}",
                        toks.len(),
                        c.n_posiciones
                    ),
                }
                .into());
            }
            parejas.push(Pareja {
                inicio,
                toks,
                fila: filas,
            });
            filas += toks.len();
        }
        Ok((parejas, filas))
    }
}

/// «Falta la matriz que una etapa debía dejar»: error interno, no un hilo caído.
fn falta() -> ErrorReranker {
    ErrorReranker::from(ErrorInferencia::SalidaAusente)
}

/// Una pareja dentro de una pasada.
pub(crate) struct Pareja<'a> {
    /// Posición absoluta de su primer token (distinta de 0 solo con troceo por `lote`).
    pub(crate) inicio: usize,
    pub(crate) toks: &'a [u32],
    /// Primera fila de la pareja en el bloque de activaciones de la pasada.
    pub(crate) fila: usize,
}

/// Posición del primer token que se puntúa de una entrada de `largo` tokens: el último
/// tramo de `lote` tokens si hay troceo y no cabe en uno, o el principio.
fn inicio_de_tramo(largo: usize, lote: usize) -> usize {
    if lote > 0 && largo > lote {
        (largo - 1) / lote * lote
    } else {
        0
    }
}

/// Sigmoide en f64 (como `logitToSigmoid` de node-llama-cpp) y devuelta en f32: así la
/// saturación a 0 o 1 ocurre donde ocurre en JavaScript. La exponencial es la propia
/// (`exp_f64`): la de `std` difiere entre sistemas en el último bit de `f64`, que tras el
/// redondeo a `f32` solo movería el resultado ante un empate casi exacto, pero la garantía de
/// los mismos bits en todo sistema (decisión D-43) no admite ni ese riesgo.
fn sigmoide(logit: f32) -> f32 {
    (1.0 / (1.0 + exp_f64(-(logit as f64)))) as f32
}

/// Pruebas de la vía GPU con el modelo real (prueba 7 de §10.2): hija de este módulo para
/// recorrer la secuencia capa a capa con las piezas privadas de las dos vías.
#[cfg(test)]
mod pruebas_gpu;

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn sigmoide_en_puntos_conocidos() {
        assert_eq!(sigmoide(0.0), 0.5);
        assert!((sigmoide(2.0) - 0.880_797).abs() < 1e-6);
        assert!(sigmoide(-40.0) < 1e-17);
        assert_eq!(sigmoide(40.0), 1.0);
        assert_eq!(sigmoide(f32::NEG_INFINITY), 0.0);
    }
}
