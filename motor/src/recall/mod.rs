//! El recall sin base de datos y sin modelo: qué entra, cuánto se pide, con qué umbrales y cómo
//! se puntúa y se ordena. La recuperación en sí (KNN, léxico, grafo) es del almacén, que entrega los
//! candidatos; el reranker es de la inferencia. Todo aquí son funciones puras que los consumen.
//!
//! Qué hay (cada pieza porta un fichero, o un trozo, de Node y se verifica contra él en
//! `motor/tests/recall_diferencial.rs` y `motor/tests/recall_puntuacion_diferencial.rs`):
//! - [`piso_adaptativo`]: relajar el umbral en una pasada garantizando N resultados
//!   (`src/adaptive-floor.js`).
//! - [`profundidad_auto`]: cuándo una consulta difusa pide un pool ancho y reordenado
//!   (`src/auto-depth.js`).
//! - [`umbrales_organicos`]: umbrales derivados de los anclajes del embebedor activo
//!   (`src/organic-thresholds.js`).
//! - [`anclajes`]: lectura de los anclajes del embebedor y derivación de umbrales, la frontera de
//!   E/S de lo anterior (`src/organic-config.js`), y escritura del fichero de anclajes
//!   (`writeAnchors` de `src/anchors.js`).
//! - [`medir_anclajes`]: la medición de A1/A2/A3 sobre una muestra del corpus con el embebedor
//!   activo (`measureAnchors` de `src/anchors.js`).
//! - [`regulador_profundidad`]: el lazo que mueve el dial `alfa` de la profundidad automática
//!   (`src/auto-depth-tuner.js`).
//! - [`intercalado`] y [`juez`]: intercalado team-draft de dos configuraciones y regla
//!   estadística de decisión del experimento (`src/interleave.js`).
//! - [`esfuerzo`]: el dial `effort` y sus presets (`src/effort.js`).
//! - Puntuación del pool (`Retrieval.recall`): [`recencia`], [`combinada`], [`dual`], [`rrf`],
//!   [`refuerzo_topic`] y quien las compone, [`puntuacion`].
//! - [`reordenado`]: el reordenado final y `order_by` (`stageReorder` de
//!   `src/core/ScoringPipeline.js`).
//! - El pool: [`pool`] (cuántos vecinos se piden, `fetchLimit`), [`umbral`] (`stageThreshold`) y
//!   [`pata_negra`] (la aplicación de la profundidad automática, `stageAutoDepth`); se verifican
//!   contra el `recall()` real en `motor/tests/recall_pool_diferencial.rs`.
//! - [`blanqueo`]: la palanca `whiten` (`src/whiten.js`), verificada en
//!   `motor/tests/blanqueo_diferencial.rs`.
//! - El recall de punta a punta: [`orquestador`] (el ORDEN de las etapas, `Retrieval.recall` y
//!   `SCORING_STAGES`), con sus entradas en [`opciones`], su resolución en [`llamada`] y su salida en
//!   [`respuesta`]; se verifica en `motor/tests/recall_orquestador_diferencial.rs`.
//! - Después del ranking: [`refresco`] (`stageRefresh`, que llama quien SIRVE el resultado y no
//!   el motor), [`expansion`] (por entidad y semántica,
//!   con su configuración) y [`cadenas`] (`stageSupersedeChain`); las consultas son del almacén.
//!   Se verifican en `motor/tests/recall_expansiones_diferencial.rs`.
//! - Antes del reranker: [`palabras`], las mejores por palabras que se le añaden para leer.
//!
//! Puerta pública: re-exportada aquí abajo; cada submódulo documenta sus tipos.

pub mod anclajes;
pub mod blanqueo;
pub mod cadenas;
pub mod combinada;
pub mod dual;
pub mod esfuerzo;
pub mod expansion;
pub mod intercalado;
pub mod juez;
pub mod llamada;
pub mod medir_anclajes;
pub mod opciones;
pub mod orquestador;
pub mod palabras;
pub mod pata_negra;
pub mod piso_adaptativo;
pub mod pool;
pub mod profundidad_auto;
pub mod puntuacion;
pub mod recencia;
pub mod refresco;
pub mod refuerzo_topic;
pub mod regulador_profundidad;
pub mod reordenado;
pub mod respuesta;
pub mod rrf;
pub mod umbral;
pub mod umbrales_organicos;

pub use blanqueo::{
    producto_escalar, resolver_componentes, Blanqueo, COMPONENTES_PREDETERMINADAS, ITERACIONES,
};
pub use cadenas::cadena_si_participa;
pub use combinada::{puntuacion_combinada, Pesos, PESOS_PREDETERMINADOS};
pub use dual::{
    similitud_de_leccion, similitud_para_puntuar, AjustesDuales, EstadisticosZ, Fusion,
    K_SIGMOIDE_PREDETERMINADA, PESO_LECCION_PREDETERMINADO,
};
pub use esfuerzo::{
    esfuerzo_admite_corte_relativo, presets_organicos, presets_predeterminados, resolver_esfuerzo,
    MandosRecall, TablaDeEsfuerzo,
};
pub use expansion::{
    expandir_por_entidad, expandir_semantica, resolver_expansion, AjustesExpansion, Anexo,
    CanalPrimario, ContextoExpansion, OpcionesExpansion, Puente,
};
pub use intercalado::{
    atribuir_victoria_de_consulta, es_resultado_primario, intercalar_team_draft, semilla_de,
    Entrelazado, Equipo,
};
pub use juez::{
    contar_victorias, decidir_experimento, probabilidad_posterior_de_b, Decision, Experimento,
    ParametrosDelJuez, TipoDeExperimento, Veredicto, Victorias,
};
pub use llamada::Llamada;
pub use opciones::{
    EntornoRecall, OpcionesDuales, OpcionesRecall, PesosDelEntorno, PesosParciales,
    PeticionRefuerzo,
};
pub use orquestador::{recuperar, FuenteDeConsulta, VectorFijo};
pub use palabras::{ConsultaPorPalabras, PorPalabras};
pub use pata_negra::{
    etapa_profundidad, profundidad_elegible, AjustesDeProfundidad, CanalesProfundos,
    EtapaProfundidad, MetaProfundidad, ModoProfundidad, SalidaDeProfundidad,
};
pub use piso_adaptativo::{
    aplicar_corte_relativo, aplicar_piso_adaptativo, normalizar_opcion_adaptativa, proximidad_de,
    ConId, ConProximidad, OpcionAdaptativa,
};
pub use pool::{
    resolver_pool_del_reordenado, vecinos_a_pedir, PeticionDeVecinos, FACTOR_CON_FILTROS,
    POOL_MINIMO, TOPE_DE_VECINOS, TOP_K_PREDETERMINADO,
};
pub use profundidad_auto::{
    decidir_profundidad_auto, resolver_config_profundidad, techo_de_similitud, ConfigProfundidad,
    DecisionProfundidad, EstadoPersistido, OpcionesProfundidad,
};
pub use puntuacion::{
    puntuar_pool, AjustesPuntuacion, CanalDual, CanalRrf, FilaPuntuable, Puntuacion,
};
pub use recencia::{ancla_ms, puntuacion_de_recencia, AnclaDeRecencia};
pub use refresco::refrescar_servidas;
pub use refuerzo_topic::{RefuerzoTopic, DELTA_TOPIC_PREDETERMINADO};
pub use regulador_profundidad::{
    decidir_alfa, MotivoRegulador, ParametrosRegulador, ResultadoRegulador,
};
pub use reordenado::{
    reordenar, OrdenDeSalida, Palancas, Reordenable, Reordenado, ANCHO_DE_BANDA_PREDETERMINADO,
};
pub use respuesta::{AvisosRecall, FilaRecall, RespuestaRecall};
pub use rrf::{puntuacion_rrf, rangos_por_posicion, K_RRF_PREDETERMINADA};
pub use umbral::{filtrar_por_umbral, supera_umbral, UMBRAL_PREDETERMINADO};
pub use umbrales_organicos::{
    bandas_de_similitud, derivar_umbrales, percentil, resumir, separacion_de_bandas,
    AnclajesCortos, BandaDeSimilitud, Resumen, Separacion, Umbrales, UmbralesDeRecall,
    CORTE_RELATIVO, MARGEN_SOBRE_EL_RUIDO_CORTO,
};
