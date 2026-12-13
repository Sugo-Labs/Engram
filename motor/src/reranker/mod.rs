//! Reranker propio de Engram: inferencia de bge-reranker-v2-m3 (GGUF Q8_0, XLM-RoBERTa
//! con cabezal de clasificación) en Rust sin dependencias de terceros. Porte de
//! `src/reranker.js` en lo que éste delega en `node-llama-cpp` (`createRankingContext` y
//! `rankAll`): tokenización, red y puntuación; y el lado del recall que lo rodea
//! (si actúa, jurisdicción parcial, modo `replace`/`rrf`, recorte de la lesson y
//! degradación suave). La descarga del modelo no es de este módulo: la hace `crate::modelos` (demonio y `engram
//! preparar`).
//!
//! - [`Reranker`]: la puerta pública de la inferencia (carga el modelo y puntúa parejas).
//! - [`tokenizador`], [`normalizador`], [`trie`]: Unigram con la segmentación de llama.cpp.
//! - [`red`]: el codificador BERT sobre los núcleos de [`crate::inferencia`].
//! - [`red_gpu`]: la vía GPU de sus capas (pesos en vídeo, búferes reservados una vez, pasadas).
//! - [`ajustes`]: variables de entorno, puerta de activación y parámetros del recall (puro).
//! - [`reordenar`]: texto de cada documento y reordenación del tramo de precisión (puro).
//! - [`proveedor`]: carga perezosa del modelo y [`rerank_o_pasar`] con degradación suave.
//!
//! Criterios heredados de Node, reproducidos a propósito:
//! - Entrada de cada pareja: `[bos] consulta [eos] [sep] documento [eos]` (el GGUF no trae
//!   plantilla de ranking). Si consulta y documento quedan vacíos no se evalúa y la
//!   puntuación es 0.
//! - La puntuación es la sigmoide del logit del cabezal: probabilidad de relevancia en
//!   [0, 1], la misma escala que consume el recall.
//! - Parejas de más de 512 tokens: Node las puntúa troceadas y mal (ver [`Opciones::lote`]);
//!   aquí por defecto se evalúan enteras, y `lote: 512` reproduce a Node (solo para las
//!   pruebas de paridad; se retira con el reranker de Node).
//! - Un lote en que ALGUNA pareja tiene un número de tokens que NO es menor que el contexto
//!   se rechaza entero con [`ErrorReranker::ParejaExcedeContexto`]; nunca se trunca. El
//!   contexto por defecto es 2048, el máximo que pide `src/reranker.js`
//!   (`contextSize: { min: 512, max: 2048 }`).
//!
//! Conducta nueva frente a Node (política G-1, `inferencia::dispositivo`): en el procesador el
//! reranker solo puntúa los primeros documentos que caben en un presupuesto de tiempo
//! ([`Reranker::puntuar_con_presupuesto`]), con el coste medido una vez por proceso
//! ([`CalibracionProcesador`]).
//!
//! GPU (G-4, G-7): si se pide (`Opciones::dispositivo`) y hay una NVIDIA apta, las capas van a la
//! gráfica ([`red_gpu`]). Cualquier fallo al prepararla deja el reranker en el procesador con el
//! motivo en [`Reranker::estado`]; un lote que falla en la GPU se repite en el procesador (con
//! G-1 si hay presupuesto) y se cuenta, y si el error deja CUDA inservible la GPU queda averiada
//! en el proceso hasta reiniciarlo.

pub mod ajustes;
pub mod normalizador;
pub mod proveedor;
pub mod red;
pub mod red_gpu;
pub mod reordenar;
pub mod reparto_gpu;
pub mod tokenizador;
pub mod trie;
mod via;

/// Pruebas 9 y 10 de la vía GPU (caídas y ciclos), hijas para ver el estado privado.
#[cfg(test)]
mod pruebas_via;

pub use ajustes::{activo_por_entorno, reranker_activo, resolver_compuerta, Ajustes, Modo};
pub use proveedor::{
    rerank_o_pasar, CandidatoRerank, ProveedorReranker, Puntuador, ResultadoRerank,
};
pub use reordenar::{aplicar_rerank, texto_documento, Candidato};

use crate::config::Config;
use crate::error::{ErrorGpu, ErrorModelo, ErrorReranker};
use crate::inferencia::dispositivo::{
    preferencia, CosteProcesador, EstadoDispositivo, Preferencia, PresupuestoProcesador,
    TramoProcesador, Variante,
};
use crate::inferencia::gguf::Gguf;
use crate::inferencia::hilos::{con_cuadrilla, hilos_por_defecto, validar_hilos};
use crate::inferencia::no_soportado;
use crate::inferencia::nucleos::{Nucleos, Tope};
use red::{Bert, Via};
use red_gpu::{RedGpu, TopeFilas, FILAS_MAXIMAS};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;
use tokenizador::Tokenizador;
use via::Dispositivo;

/// Contexto por defecto (tokens): el techo de `createRankingContext` en `src/reranker.js`.
pub const CONTEXTO_POR_DEFECTO: usize = 2048;

/// Tokens del documento de la pareja sintética de la calibración: con 128 la medida cuesta del
/// orden de 0,1-0,2 s (lo que fija G-1) y es bastante larga para que el coste fijo de cada
/// pasada (sincronizar los hilos en cada capa) no domine la medida.
pub const TOKENS_CALIBRACION: usize = 128;

/// Texto del que salen los tokens de la calibración. Cualquier texto real sirve: el coste de la
/// red depende de cuántos tokens hay, no de cuáles; se toma uno real para que todos los ids
/// sean válidos en cualquier vocabulario.
const TEXTO_CALIBRACION: &str =
    "La memoria asociativa recupera recuerdos por su parecido con la situación de ahora.";

/// Opciones de carga del [`Reranker`].
#[derive(Debug, Clone)]
pub struct Opciones {
    /// Hilos de cálculo por pasada (el que llama cuenta como uno). Con 1 no se crea
    /// ningún hilo.
    pub hilos: usize,
    /// Contexto en tokens: una pareja con este número de tokens o más se rechaza. No puede
    /// superar las posiciones que tiene el modelo.
    pub contexto: usize,
    /// Tokens por tramo de evaluación. `0` (por defecto) evalúa siempre la pareja entera,
    /// que es lo que el modelo sabe hacer.
    ///
    /// `512` reproduce un DEFECTO de node-llama-cpp, que trocea la entrada en tramos de 512
    /// sin que cada uno vea a los anteriores y puntúa solo el último (ver
    /// [`red::Bert::puntuar_lote`]); solo cambia el resultado de las parejas de más de
    /// `lote` tokens (en Engram, casi ninguna: consulta más trigger y lesson de 900
    /// caracteres ronda los 300-400 tokens). Existe ÚNICAMENTE como apoyo de las pruebas de
    /// paridad contra Node y se retirará cuando se borre el reranker de Node: ningún
    /// llamante de producción debe usarlo.
    pub lote: usize,
    /// Techo de instrucciones del procesador; `Tope::Ninguno` usa las mejores. Existe
    /// para verificar el camino escalar y el vectorial en la misma máquina.
    pub tope: Tope,
    /// Dispositivo pedido (`ENGRAM_GPU`, `ENGRAM_DEVICE`). Por defecto, el del entorno del
    /// proceso: el procesador salvo que se pida GPU (G-4).
    pub dispositivo: Preferencia,
}

impl Default for Opciones {
    fn default() -> Self {
        Opciones {
            hilos: hilos_por_defecto(),
            contexto: CONTEXTO_POR_DEFECTO,
            lote: 0,
            tope: Tope::Ninguno,
            // Entorno VACÍO a propósito: el entorno del proceso lo lee un solo dueño (`modelos`,
            // que construye las opciones de producción a mano con su `Config`); un `Default`
            // que lo releyera sería una segunda vía y haría las pruebas dependientes de la
            // máquina. Sin variables, `preferencia` da procesador.
            dispositivo: preferencia(&Config::default()),
        }
    }
}

/// Reranker: modelo y tokenizador cargados en memoria.
///
/// Es `Send + Sync` y se puede compartir entre hilos (`Arc<Reranker>`). Las llamadas
/// concurrentes se SERIALIZAN (cada una usa los `hilos` de las opciones): repartir los
/// mismos núcleos entre varias pasadas a la vez no aceleraría nada y multiplicaría la
/// memoria de trabajo. El modelo se libera al soltar el valor.
pub struct Reranker {
    tokenizador: Tokenizador,
    red: Bert,
    opciones: Opciones,
    /// Turno de cálculo: ver el comentario de la estructura.
    turno: Mutex<()>,
    dispositivo: Dispositivo,
}

impl Reranker {
    /// Carga el GGUF de `ruta` (bge-reranker-v2-m3, Q8_0).
    ///
    /// Falla con [`ErrorReranker::Modelo`] ([`ErrorModelo::Inferencia`] si el fichero no se
    /// puede leer o está corrupto, `ModeloNoSoportado` si no es un reranker BERT que se sepa
    /// ejecutar, `OpcionInvalida` si los hilos o el contexto no tienen sentido).
    ///
    /// La GPU nunca hace fallar la carga: si se pide y no se puede usar, el reranker queda en el
    /// procesador y el motivo en [`Reranker::estado`]. El tope de filas por pasada de la GPU debe
    /// admitir la pareja más larga que acepta el contexto (§6.4 de la especificación).
    ///
    /// # Errors
    ///
    /// [`ErrorReranker::Modelo`] si el fichero no se puede leer o está corrupto, no es un reranker
    /// BERT ejecutable o los hilos o el contexto no son válidos.
    pub fn cargar(ruta: &Path, opciones: Opciones) -> Result<Reranker, ErrorReranker> {
        let tope = TopeFilas {
            minimo: opciones.contexto,
            techo: FILAS_MAXIMAS,
        };
        Reranker::cargar_con(ruta, opciones, |bert, indice, variante| {
            RedGpu::subir(bert, indice, variante, tope)
        })
    }

    /// [`Reranker::cargar`] con la subida a la GPU dada: la puerta de las pruebas de caídas.
    pub(crate) fn cargar_con(
        ruta: &Path,
        opciones: Opciones,
        subir: impl FnOnce(&Bert, i32, Variante) -> Result<RedGpu, ErrorGpu>,
    ) -> Result<Reranker, ErrorReranker> {
        validar_hilos(opciones.hilos)?;
        // Con menos de 5 tokens no cabe ni la pareja vacía más un token por lado.
        if opciones.contexto < 5 {
            return Err(ErrorModelo::opcion_invalida(format!(
                "el contexto debe ser al menos 5 (llegó {})",
                opciones.contexto
            ))
            .into());
        }
        let gguf = Gguf::abrir(ruta)?;
        let tokenizador = Tokenizador::desde_gguf(&gguf)?;
        let mut red = Bert::cargar(&gguf, Nucleos::detectar(opciones.tope))?;
        // Pasadas las posiciones de la tabla absoluta no hay embedding de posición que sumar.
        let posiciones = red.config().n_posiciones;
        if opciones.contexto > posiciones {
            return Err(ErrorModelo::opcion_invalida(format!(
                "el contexto {} supera las {posiciones} posiciones del modelo",
                opciones.contexto
            ))
            .into());
        }
        if tokenizador.vocabulario() != red.config().n_vocab {
            return no_soportado(
                "el vocabulario del tokenizador no coincide con la tabla de embeddings",
            );
        }
        // Lo último: la GPU solo se prepara con el modelo ya validado.
        let dispositivo = Dispositivo::preparar(&mut red, opciones.dispositivo.clone(), subir);
        Ok(Reranker {
            tokenizador,
            red,
            opciones,
            turno: Mutex::new(()),
            dispositivo,
        })
    }

    /// Opciones con las que se cargó.
    pub fn opciones(&self) -> &Opciones {
        &self.opciones
    }

    /// Nombre del nivel en uso: `gpu-tensores` o `gpu-dp4a` si las capas van a la GPU, y si no
    /// el de las instrucciones del procesador (`escalar`, `avx2`, `avx-vnni`).
    pub fn nivel(&self) -> &'static str {
        match (self.dispositivo.via(), self.red.gpu().map(RedGpu::variante)) {
            (Via::Gpu, Some(Variante::Tensores)) => "gpu-tensores",
            (Via::Gpu, Some(Variante::Dp4a)) => "gpu-dp4a",
            _ => self.red.nucleos().nombre(),
        }
    }

    /// Estado del dispositivo para `admin.status` y `doctor`: lo pedido, lo que se usa, por qué
    /// no la GPU si se pidió, y las caídas al procesador desde la carga.
    pub fn estado(&self) -> EstadoDispositivo {
        self.dispositivo.estado()
    }

    /// Ids de `texto` sin símbolos especiales (lo que daría `tokenize(texto, false)` en Node).
    ///
    /// # Errors
    ///
    /// [`ErrorReranker`] si el texto no se puede normalizar ni tokenizar.
    pub fn tokenizar(&self, texto: &str) -> Result<Vec<u32>, ErrorReranker> {
        self.tokenizador.tokenizar(texto)
    }

    /// Entrada completa de la pareja (`[bos] consulta [eos] [sep] documento [eos]`) tal
    /// como se le pasaría al modelo.
    ///
    /// # Errors
    ///
    /// [`ErrorReranker`] si el texto no se puede normalizar ni tokenizar.
    pub fn tokenizar_pareja(
        &self,
        consulta: &str,
        documento: &str,
    ) -> Result<Vec<u32>, ErrorReranker> {
        Ok(self.tokenizador.pareja(
            &self.tokenizador.tokenizar(consulta)?,
            &self.tokenizador.tokenizar(documento)?,
        ))
    }

    /// Puntúa cada documento frente a la consulta: probabilidad de relevancia en [0, 1],
    /// en el orden de `documentos` (misma escala que `rankAll` de Node).
    ///
    /// Se tokeniza y valida TODO el lote antes de calcular nada: si alguna pareja no cabe
    /// en el contexto devuelve [`ErrorReranker::ParejaExcedeContexto`] (con la que más
    /// ocupa) sin haber gastado cálculo, igual que Node falla el lote entero. Una lista
    /// vacía da una lista vacía.
    ///
    /// # Errors
    ///
    /// [`ErrorReranker::ParejaExcedeContexto`] si alguna pareja no cabe en el contexto;
    /// [`ErrorReranker`] si falla el cálculo.
    pub fn puntuar(&self, consulta: &str, documentos: &[&str]) -> Result<Vec<f32>, ErrorReranker> {
        let entradas = self.entradas(consulta, documentos)?;
        if let Some(puntos) = self.en_gpu(&entradas)? {
            return Ok(puntos);
        }
        self.puntuar_entradas(&entradas, Via::Procesador)
    }

    /// Como [`Reranker::puntuar`], con la política G-1 del procesador: puntúa solo los
    /// primeros documentos que caben en `presupuesto` y devuelve sus puntuaciones (un prefijo
    /// de `documentos`, de al menos `DOCUMENTOS_MINIMOS_PROCESADOR`).
    ///
    /// El lote entero se tokeniza y valida igual que en `puntuar` (la regla del contexto no
    /// cambia por el presupuesto). El coste sale de `calibracion`, que lo mide la primera vez.
    ///
    /// En la GPU no hay presupuesto: se puntúan todos. Si el lote falla en ella, se repite aquí
    /// con el presupuesto (G-7).
    ///
    /// # Errors
    ///
    /// Los de `puntuar`, los de la calibración y
    /// [`ErrorReranker::SinPresupuestoEnProcesador`] si no caben los documentos mínimos.
    pub fn puntuar_con_presupuesto(
        &self,
        consulta: &str,
        documentos: &[&str],
        presupuesto: PresupuestoProcesador,
        calibracion: &CalibracionProcesador,
    ) -> Result<Vec<f32>, ErrorReranker> {
        let entradas = self.entradas(consulta, documentos)?;
        if let Some(puntos) = self.en_gpu(&entradas)? {
            return Ok(puntos);
        }
        let decision = match presupuesto.sin_medir(entradas.len()) {
            Some(d) => d,
            None => {
                let coste = calibracion.coste(self)?;
                let tokens: Vec<usize> = entradas.iter().map(Vec::len).collect();
                presupuesto.tramo(coste, &tokens)
            }
        };
        let n = admitir(decision)?;
        self.puntuar_entradas(&entradas[..n.min(entradas.len())], Via::Procesador)
    }

    /// Puntúa en la GPU si es la vía vigente. `Ok(None)` si toca el procesador: porque la vía es
    /// esa o porque el lote falló en la GPU (la caída queda anotada y, si es pegajosa, la GPU
    /// averiada). Un error que no es de la GPU (un token fuera de vocabulario...) se devuelve: en
    /// el procesador fallaría igual.
    fn en_gpu(&self, entradas: &[Vec<u32>]) -> Result<Option<Vec<f32>>, ErrorReranker> {
        if self.dispositivo.via() != Via::Gpu {
            return Ok(None);
        }
        match self.puntuar_entradas(entradas, Via::Gpu) {
            Ok(puntos) => Ok(Some(puntos)),
            Err(ErrorReranker::Gpu(e)) => {
                self.dispositivo.caida(&e);
                Ok(None)
            }
            Err(otro) => Err(otro),
        }
    }

    /// Mide el coste por token de esta red en este procesador (G-1).
    ///
    /// Primero una pasada de calentamiento con una pareja mínima, que ya recorre TODOS los
    /// pesos: la primera lectura tras cargar paga fallos de página y cachés frías, y esa medida
    /// se quedaría para todo el proceso (menos documentos reordenados sin motivo). Después se
    /// cronometra una pareja sintética de [`TOKENS_CALIBRACION`] tokens de documento (menos si
    /// el contexto no la admite), con los mismos hilos que las puntuaciones.
    ///
    /// # Errors
    ///
    /// Los de la tokenización y la red, y [`ErrorModelo::OpcionInvalida`] si el contexto es tan
    /// pequeño que no cabe ni una pareja con un token de documento.
    pub fn calibrar(&self) -> Result<CosteProcesador, ErrorReranker> {
        let ids = self.tokenizador.tokenizar(TEXTO_CALIBRACION)?;
        // La pareja añade 4 símbolos y debe quedar por DEBAJO del contexto.
        let largo = TOKENS_CALIBRACION.min(self.opciones.contexto.saturating_sub(5));
        let documento: Vec<u32> = ids.iter().copied().cycle().take(largo).collect();
        let pareja = self.tokenizador.pareja(&[], &documento);
        let minima = self
            .tokenizador
            .pareja(&[], documento.get(..1).unwrap_or(&[]));
        let sin_pareja = || {
            ErrorReranker::from(ErrorModelo::opcion_invalida(format!(
                "el contexto {} no admite la pareja de calibración del presupuesto del procesador",
                self.opciones.contexto
            )))
        };
        if pareja.is_empty() {
            return Err(sin_pareja());
        }
        // Siempre en el procesador: es su coste el que se mide, aunque haya GPU.
        self.puntuar_entradas(&[minima], Via::Procesador)?;
        let inicio = Instant::now();
        self.puntuar_entradas(std::slice::from_ref(&pareja), Via::Procesador)?;
        CosteProcesador::medido(pareja.len(), inicio.elapsed()).ok_or_else(sin_pareja)
    }

    /// Tokeniza las parejas y valida el contexto (ver [`Reranker::puntuar`]).
    fn entradas(
        &self,
        consulta: &str,
        documentos: &[&str],
    ) -> Result<Vec<Vec<u32>>, ErrorReranker> {
        let ids_consulta = self.tokenizador.tokenizar(consulta)?;
        let mut entradas = Vec::with_capacity(documentos.len());
        for doc in documentos {
            let ids_doc = self.tokenizador.tokenizar(doc)?;
            entradas.push(self.tokenizador.pareja(&ids_consulta, &ids_doc));
        }
        let mayor = entradas
            .iter()
            .enumerate()
            .max_by_key(|(_, e)| e.len())
            .map(|(i, e)| (i, e.len()));
        if let Some((documento, tokens)) = mayor {
            if tokens >= self.opciones.contexto {
                return Err(ErrorReranker::ParejaExcedeContexto {
                    documento,
                    tokens,
                    contexto: self.opciones.contexto,
                });
            }
        }
        Ok(entradas)
    }

    /// Puntúa parejas ya tokenizadas y validadas por `via`, con el turno de cálculo tomado.
    fn puntuar_entradas(&self, entradas: &[Vec<u32>], via: Via) -> Result<Vec<f32>, ErrorReranker> {
        // Un turno envenenado (pánico de otro hilo durante el cálculo) no deja datos
        // inconsistentes: el candado no protege estado, solo ordena el acceso.
        let _turno = self.turno.lock().unwrap_or_else(PoisonError::into_inner);
        con_cuadrilla(self.opciones.hilos, |cuad| {
            // Node no evalúa una entrada vacía y devuelve 0: solo van al modelo las demás,
            // todas juntas para que compartan las lecturas de pesos de cada capa.
            let con_contenido: Vec<usize> = (0..entradas.len())
                .filter(|&i| !entradas[i].is_empty())
                .collect();
            let a_puntuar: Vec<&[u32]> = con_contenido
                .iter()
                .map(|&i| entradas[i].as_slice())
                .collect();
            let puntos = self
                .red
                .puntuar_lote(cuad, &a_puntuar, self.opciones.lote, via)?;
            let mut todos = vec![0.0; entradas.len()];
            for (i, p) in con_contenido.into_iter().zip(puntos) {
                todos[i] = p;
            }
            Ok(todos)
        })
    }
}

/// La decisión G-1 como resultado: cuántos documentos se puntúan, o el error que el recall
/// convierte en «orden por similitud» con su motivo. Único sitio que traduce la decisión, para
/// que el proveedor (que decide antes de cargar con presupuesto 0) y el reranker digan lo mismo.
pub(crate) fn admitir(decision: TramoProcesador) -> Result<usize, ErrorReranker> {
    match decision {
        TramoProcesador::Primeros(n) => Ok(n),
        TramoProcesador::NoCaben {
            caben,
            presupuesto_ms,
        } => Err(ErrorReranker::SinPresupuestoEnProcesador {
            caben,
            presupuesto_ms,
        }),
    }
}

/// Medida del coste del reranker en el procesador, tomada UNA vez (G-1).
///
/// Vive en quien dura todo el proceso del demonio (`ProveedorReranker`) y no en el
/// [`Reranker`], que se suelta por inactividad: así la medida no se repite al recargar y la
/// misma consulta reordena siempre los mismos documentos. El candado se mantiene durante la
/// medida, de modo que dos recalls simultáneos con la medida pendiente comparten una sola.
#[derive(Debug, Default)]
pub struct CalibracionProcesador {
    coste: Mutex<Option<CosteProcesador>>,
}

impl CalibracionProcesador {
    /// El coste medido, midiéndolo ahora con `reranker` si aún no se ha hecho. Si la medida
    /// falla no se guarda nada y la siguiente llamada reintenta.
    ///
    /// # Errors
    ///
    /// Los de [`Reranker::calibrar`].
    pub fn coste(&self, reranker: &Reranker) -> Result<CosteProcesador, ErrorReranker> {
        // Un candado envenenado no deja estado inconsistente: solo guarda un `Option` `Copy`.
        let mut hueco = self.coste.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(c) = *hueco {
            return Ok(c);
        }
        let c = reranker.calibrar()?;
        *hueco = Some(c);
        Ok(c)
    }

    /// El coste ya medido, sin medir (`None` si aún no se ha medido).
    pub fn medido(&self) -> Option<CosteProcesador> {
        *self.coste.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
