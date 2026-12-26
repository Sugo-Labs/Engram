//! La medición: pasa cada caso del conjunto golden por el recall del modo elegido y calcula las
//! métricas por consulta y los agregados (porte de `runEval` de `bin/eval.js`).
//!
//! El recall NO se reimplementa aquí: cada consulta entra por [`recuperar_con_opciones`], la misma
//! puerta de las herramientas, con las opciones que fija [`opciones_de_recall`] para el modo. Las
//! fórmulas son de [`super::metricas`]. Este módulo solo orquesta y agrega.
//!
//! Puerta pública: [`Parametros`], [`Reordenado`], [`evaluar`], [`Resultado`], [`Entrada`],
//! [`Medida`], [`Agregado`], [`Categoria`] y [`TechoRuido`].

use std::collections::HashSet;

use super::banco::Caso;
use super::metricas::{
    media, mediana, ndcg_en_k, precision_en_k, r3, rango_reciproco, recall_en_k,
};
use super::modos::{opciones_de_recall, superan_filtro_dinamico, ConfigHook, Modo};
use crate::almacen::Almacen;
use crate::consola::recuperar::recuperar_con_opciones;
use crate::inferencia::dispositivo::PresupuestoProcesador;
use crate::json::{Objeto, Valor};
use crate::recall::{
    ConsultaPorPalabras, EntornoRecall, FilaRecall, FuenteDeConsulta, OpcionesRecall, PorPalabras,
};
use crate::reranker::ajustes::{Ajustes, Modo as ModoRerank};
use crate::reranker::proveedor::{rerank_o_pasar, Puntuador};

/// Reordenación opcional con el reranker (`--rerank`): lo que no se fija sale del entorno.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Reordenado {
    /// `--rerank-pool`.
    pub pool: Option<usize>,
    /// `--rerank-words`.
    pub palabras: Option<usize>,
    /// `--rerank-trunc`.
    pub recorte: Option<usize>,
    /// `--rerank-mode`.
    pub modo: Option<ModoRerank>,
}

/// Lo que fija la línea de órdenes para una medición.
pub struct Parametros<'a> {
    /// Camino de recuperación.
    pub modo: Modo,
    /// Corte de precisión, recall y nDCG.
    pub k: usize,
    /// Candidatos que se piden al recall.
    pub candidatos: usize,
    /// `lesson_weight` del modo dual.
    pub peso_leccion: f64,
    /// Configuración del hook (umbrales del modo `hook` y de `hook_survivors`).
    pub hook: &'a ConfigHook,
    /// Reranker, si se pide.
    pub reordenado: Option<Reordenado>,
    /// Ajustes del reranker leídos del entorno (lo que `Reordenado` no fije).
    pub ajustes_rerank: Ajustes,
}

/// Métricas de una consulta con relevantes.
#[derive(Debug, Clone, PartialEq)]
pub struct Positiva {
    /// Precisión@k.
    pub precision: f64,
    /// Recall@k.
    pub recall: f64,
    /// Rango recíproco del primer relevante.
    pub rr: f64,
    /// nDCG@k.
    pub ndcg: f64,
    /// Posición (desde 1) del primer relevante; `None` si ninguno está en la ventana.
    pub rango_acierto: Option<usize>,
    /// ¿Algún relevante en la ventana?
    pub encontrada: bool,
    /// Relevantes recuperados que superan el umbral del hook.
    pub sobreviven_hook: usize,
    /// ¿Algún relevante sobrevive al filtro dinámico (lo que de verdad se inyecta)?
    pub inyectada: bool,
    /// Separabilidad: mejor similitud de un relevante menos la del mejor no relevante; `None` sin
    /// relevantes o sin no relevantes en la ventana.
    pub brecha: Option<f64>,
}

/// Lo medido en una consulta: negativa (nada prohibido en el top-k) o positiva.
#[derive(Debug, Clone, PartialEq)]
pub enum Medida {
    /// Consulta sin relevantes: violan los prohibidos que asoman en el top-k.
    Negativa {
        /// Ningún prohibido en el top-k.
        limpia: bool,
        /// Los prohibidos que asomaron.
        violadores: Vec<i64>,
    },
    /// Consulta con relevantes.
    Positiva(Positiva),
}

/// El resultado de una consulta.
#[derive(Debug, Clone, PartialEq)]
pub struct Entrada {
    /// Caso medido (con su id, familia, categoría y verdad terreno).
    pub caso: Caso,
    /// Ids recuperados, recortados a la ventana de candidatos.
    pub ordenados: Vec<i64>,
    /// Similitud del primero (redondeada), `None` sin resultados.
    pub sim_superior: Option<f64>,
    /// Lo medido.
    pub medida: Medida,
}

/// Desglose por categoría de las consultas positivas.
#[derive(Debug, Clone, PartialEq)]
pub struct Categoria {
    /// Nombre (`single` si el caso no declara categoría).
    pub nombre: String,
    /// Consultas de la categoría.
    pub n: usize,
    /// Fracción con algún relevante en la ventana.
    pub found_rate: f64,
    /// Rango recíproco medio.
    pub mrr: f64,
    /// Recall@k medio (sobre el CONJUNTO de relevantes: lo que importa en multi-hop).
    pub recall: f64,
}

/// Techo de ruido del banco: la similitud de las consultas-basura.
#[derive(Debug, Clone, PartialEq)]
pub struct TechoRuido {
    /// Consultas `noise-floor`.
    pub n: usize,
    /// Mediana de su mejor similitud.
    pub mediana: Option<f64>,
    /// Máximo de su mejor similitud.
    pub maximo: f64,
}

/// Agregados del banco (todos redondeados a milésimas, como se imprimen y se congelan).
#[derive(Debug, Clone, PartialEq)]
pub struct Agregado {
    /// Modo medido.
    pub modo: Modo,
    /// Corte.
    pub k: usize,
    /// Casos totales.
    pub n_casos: usize,
    /// Con relevantes.
    pub n_positivos: usize,
    /// Sin relevantes.
    pub n_negativos: usize,
    /// Precisión@k media.
    pub precision: f64,
    /// Recall@k medio.
    pub recall: f64,
    /// Rango recíproco medio.
    pub mrr: f64,
    /// nDCG@k medio.
    pub ndcg: f64,
    /// Fracción con algún relevante en la ventana.
    pub found_rate: f64,
    /// Lo mismo tras el filtro dinámico (en los modos sin filtro coincide con `found_rate`).
    pub found_rate_inyectado: f64,
    /// Negativas limpias.
    pub negativos_limpios: usize,
    /// Negativas totales.
    pub negativos_total: usize,
    /// Mediana de la separabilidad (termómetro de saturación del coseno).
    pub separabilidad: Option<f64>,
    /// Consultas de serendipia.
    pub n_serendipia: usize,
    /// Fracción de serendipia encontrada; `None` si no hay.
    pub serendipia_found: Option<f64>,
    /// Desglose por categoría, en orden de aparición.
    pub por_categoria: Vec<Categoria>,
    /// Techo de ruido, si el banco lo trae.
    pub techo_ruido: Option<TechoRuido>,
}

impl Agregado {
    /// Las cinco métricas que el gate compara con la línea base, con el nombre con el que se
    /// congelan.
    pub fn comparables(&self) -> [(&'static str, f64); 5] {
        [
            ("precision_at_k", self.precision),
            ("recall_at_k", self.recall),
            ("mrr", self.mrr),
            ("ndcg_at_k", self.ndcg),
            ("found_rate", self.found_rate),
        ]
    }
}

/// Todo lo medido.
#[derive(Debug, Clone, PartialEq)]
pub struct Resultado {
    /// Agregados.
    pub agregado: Agregado,
    /// Una entrada por caso, en el orden del conjunto.
    pub entradas: Vec<Entrada>,
}

impl Resultado {
    /// Entradas con relevantes y su medida.
    pub fn positivas(&self) -> impl Iterator<Item = (&Entrada, &Positiva)> {
        self.entradas.iter().filter_map(|e| match &e.medida {
            Medida::Positiva(p) => Some((e, p)),
            Medida::Negativa { .. } => None,
        })
    }
}

/// Similitud como número (`null` cuenta 0 en las comparaciones y la aritmética de JS).
fn sim(f: &FilaRecall) -> f64 {
    f.similitud.unwrap_or(0.0)
}

/// Mide una consulta ya recuperada.
fn medir(
    caso: &Caso,
    filas: &[FilaRecall],
    p: &Parametros<'_>,
    inyectables: &HashSet<i64>,
) -> Entrada {
    let ordenados: Vec<i64> = filas.iter().map(|f| f.memoria.id.valor()).collect();
    let relevantes: HashSet<i64> = caso.relevantes.iter().copied().collect();
    let prohibidos: HashSet<i64> = caso.prohibidos.iter().copied().collect();
    let medida = if relevantes.is_empty() {
        let violadores: Vec<i64> = ordenados
            .iter()
            .take(p.k)
            .filter(|id| prohibidos.contains(id))
            .copied()
            .collect();
        Medida::Negativa {
            limpia: violadores.is_empty(),
            violadores,
        }
    } else {
        let rr = rango_reciproco(&ordenados, &relevantes);
        let rel_sims: Vec<f64> = filas
            .iter()
            .filter(|f| relevantes.contains(&f.memoria.id.valor()))
            .map(sim)
            .collect();
        let otras: Vec<f64> = filas
            .iter()
            .filter(|f| !relevantes.contains(&f.memoria.id.valor()))
            .map(sim)
            .collect();
        let mejor = |xs: &[f64]| xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        Medida::Positiva(Positiva {
            precision: precision_en_k(&ordenados, &relevantes, p.k),
            recall: recall_en_k(&ordenados, &relevantes, p.k).unwrap_or(0.0),
            rr,
            ndcg: ndcg_en_k(&ordenados, &relevantes, p.k).unwrap_or(0.0),
            rango_acierto: (rr > 0.0).then(|| (1.0 / rr).round() as usize),
            encontrada: rr > 0.0,
            sobreviven_hook: filas
                .iter()
                .filter(|f| relevantes.contains(&f.memoria.id.valor()) && sim(f) >= p.hook.umbral)
                .count(),
            inyectada: relevantes.iter().any(|id| inyectables.contains(id)),
            brecha: (!rel_sims.is_empty() && !otras.is_empty())
                .then(|| r3(mejor(&rel_sims) - mejor(&otras))),
        })
    };
    Entrada {
        caso: caso.clone(),
        ordenados: ordenados.iter().take(p.candidatos).copied().collect(),
        sim_superior: filas.first().map(|f| r3(sim(f))),
        medida,
    }
}

/// Fracción (como media de 0/1) de las positivas que cumplen `cumple`.
fn fraccion<'a>(
    positivas: impl IntoIterator<Item = &'a Positiva>,
    cumple: impl Fn(&Positiva) -> bool,
) -> f64 {
    media(
        positivas
            .into_iter()
            .map(|p| Some(f64::from(u8::from(cumple(p))))),
    )
}

/// Agrega las entradas (porte del bloque «Agregados» de `runEval`).
fn agregar(entradas: &[Entrada], p: &Parametros<'_>) -> Agregado {
    let positivas: Vec<(&Entrada, &Positiva)> = entradas
        .iter()
        .filter_map(|e| match &e.medida {
            Medida::Positiva(m) => Some((e, m)),
            Medida::Negativa { .. } => None,
        })
        .collect();
    let negativas: Vec<(&Entrada, bool)> = entradas
        .iter()
        .filter_map(|e| match &e.medida {
            Medida::Negativa { limpia, .. } => Some((e, *limpia)),
            Medida::Positiva(_) => None,
        })
        .collect();
    let m = |f: fn(&Positiva) -> f64| r3(media(positivas.iter().map(|(_, x)| Some(f(x)))));
    let serendipia: Vec<&Positiva> = positivas
        .iter()
        .filter(|(e, _)| e.caso.categoria.as_deref() == Some("serendipia"))
        .map(|(_, x)| *x)
        .collect();
    // Por categoría, en orden de primera aparición (como las claves de un objeto de JS).
    let mut nombres: Vec<String> = Vec::new();
    for (e, _) in &positivas {
        let c = e
            .caso
            .categoria
            .clone()
            .unwrap_or_else(|| "single".to_owned());
        if !nombres.contains(&c) {
            nombres.push(c);
        }
    }
    let por_categoria = nombres
        .into_iter()
        .map(|nombre| {
            let es: Vec<&Positiva> = positivas
                .iter()
                .filter(|(e, _)| e.caso.categoria.as_deref().unwrap_or("single") == nombre.as_str())
                .map(|(_, x)| *x)
                .collect();
            Categoria {
                n: es.len(),
                found_rate: r3(fraccion(es.iter().copied(), |x| x.encontrada)),
                mrr: r3(media(es.iter().map(|x| Some(x.rr)))),
                recall: r3(media(es.iter().map(|x| Some(x.recall)))),
                nombre,
            }
        })
        .collect();
    let ruido: Vec<&Entrada> = negativas
        .iter()
        .filter(|(e, _)| e.caso.categoria.as_deref() == Some("noise-floor"))
        .map(|(e, _)| *e)
        .collect();
    let techo_ruido = (!ruido.is_empty()).then(|| TechoRuido {
        n: ruido.len(),
        mediana: mediana(ruido.iter().map(|e| e.sim_superior)),
        maximo: r3(ruido
            .iter()
            .map(|e| e.sim_superior.unwrap_or(0.0))
            .fold(f64::NEG_INFINITY, f64::max)),
    });
    Agregado {
        modo: p.modo,
        k: p.k,
        n_casos: entradas.len(),
        n_positivos: positivas.len(),
        n_negativos: negativas.len(),
        precision: m(|x| x.precision),
        recall: m(|x| x.recall),
        mrr: m(|x| x.rr),
        ndcg: m(|x| x.ndcg),
        found_rate: r3(fraccion(positivas.iter().map(|(_, x)| *x), |x| {
            x.encontrada
        })),
        found_rate_inyectado: r3(fraccion(positivas.iter().map(|(_, x)| *x), |x| x.inyectada)),
        negativos_limpios: negativas.iter().filter(|(_, l)| *l).count(),
        negativos_total: negativas.len(),
        separabilidad: mediana(positivas.iter().map(|(_, x)| x.brecha)),
        n_serendipia: serendipia.len(),
        serendipia_found: (!serendipia.is_empty())
            .then(|| r3(fraccion(serendipia.iter().copied(), |x| x.encontrada))),
        por_categoria,
        techo_ruido,
    }
}

/// Lo que comparten la medición y el barrido: el almacén sobre el que se mide, el embebedor de
/// consultas, el entorno del recall y el instante de las llamadas. Es el ÚNICO sitio que embebe una
/// consulta del banco y que la pasa al recall, con los filtros temporales del caso.
pub struct Medicion<'a> {
    /// Copia de la base que se mide.
    pub almacen: &'a mut Almacen,
    /// Quien embebe las consultas.
    pub consultas: &'a dyn FuenteDeConsulta,
    /// Entorno del recall.
    pub entorno: &'a EntornoRecall,
    /// Instante de las llamadas.
    pub ahora: i64,
}

impl Medicion<'_> {
    /// Vector de la consulta del caso. Se calcula una vez y se reutiliza (los brazos del barrido).
    ///
    /// # Errors
    /// El mensaje del fallo del embebedor.
    pub fn vector(&self, caso: &Caso) -> Result<Vec<f32>, String> {
        self.consultas
            .vector_de_consulta(&caso.consulta)
            .map_err(|e| e.to_string())
    }

    /// Recall del caso con `opciones` más sus filtros temporales: los casos «as-of» del Golden v2
    /// fijan un instante (`created_before`) y/o piden las supersedidas, porque su verdad es la
    /// versión vigente ENTONCES.
    ///
    /// # Errors
    /// El mensaje del fallo del recall.
    pub fn recuperar(
        &mut self,
        caso: &Caso,
        vector: &[f32],
        opciones: &Objeto,
    ) -> Result<Vec<FilaRecall>, String> {
        recuperar_con_opciones(
            self.almacen,
            vector,
            &caso.consulta,
            opciones,
            self.entorno,
            self.ahora,
        )
    }

    /// Añade a `filas` los candidatos por palabras que pide `ajustes`, con los filtros del caso.
    fn anadir_por_palabras(
        &mut self,
        caso: &Caso,
        vector: &[f32],
        opciones: &Objeto,
        filas: &mut Vec<FilaRecall>,
        ajustes: &Ajustes,
    ) -> Result<PorPalabras, String> {
        let opciones = OpcionesRecall::desde_js(opciones);
        let consulta = ConsultaPorPalabras {
            texto: &caso.consulta,
            vector,
            filtros: opciones.filtros(),
        };
        self.almacen
            .leer(|l| PorPalabras::anadir(l, &consulta, filas, ajustes))
            .map_err(|e| e.mensaje_cliente())
    }
}

/// Las opciones del modo con lo que fija el caso (fecha límite y supersedidas).
pub(super) fn opciones_del_caso(caso: &Caso, mut opciones: Objeto) -> Objeto {
    if let Some(t) = caso.creada_hasta {
        opciones.insertar("created_before", Valor::Numero(t));
    }
    if caso.incluir_supersedidas {
        opciones.insertar("include_superseded", Valor::Booleano(true));
    }
    opciones
}

/// Mide `casos` con el modo de `p`. `topics` son los topics del corpus (solo los usa el modo
/// `hook`).
///
/// # Errors
/// El mensaje de un fallo del embebedor, del recall o del reranker. Si el reranker degrada se
/// falla en vez de pasar la lista densa: medir «con reranker» una lista sin reordenar daría una
/// cifra que miente.
pub fn evaluar(
    m: &mut Medicion<'_>,
    casos: &[Caso],
    reranker: &dyn Puntuador,
    topics: &[String],
    p: &Parametros<'_>,
) -> Result<Resultado, String> {
    let mut entradas = Vec::with_capacity(casos.len());
    for caso in casos {
        let vector = m.vector(caso)?;
        let opciones = opciones_de_recall(
            p.modo,
            &caso.consulta,
            p.hook,
            topics,
            p.candidatos,
            p.peso_leccion,
        );
        let opciones = opciones_del_caso(caso, opciones);
        let mut filas = m.recuperar(caso, &vector, &opciones)?;
        if let Some(r) = p.reordenado {
            let ajustes = Ajustes {
                pool: r.pool.unwrap_or(p.ajustes_rerank.pool),
                palabras: r.palabras.unwrap_or(p.ajustes_rerank.palabras),
                trunc: r.recorte.unwrap_or(p.ajustes_rerank.trunc),
                modo: r.modo.unwrap_or(p.ajustes_rerank.modo),
                // Un banco mide la calidad del reranker entero: el presupuesto de tiempo del
                // procesador es del servicio en vivo (cortaría el pool y cambiaría lo medido) y Node
                // puntuaba todo el pool.
                presupuesto_cpu: PresupuestoProcesador::SinLimite,
                ..p.ajustes_rerank
            };
            let anadidas = m.anadir_por_palabras(caso, &vector, &opciones, &mut filas, &ajustes)?;
            let resultado =
                rerank_o_pasar(reranker, &caso.consulta, filas, &anadidas.ajustes(&ajustes));
            if let Some(aviso) = resultado.aviso {
                return Err(aviso);
            }
            filas = anadidas
                .recortar(resultado.lista)
                .into_iter()
                .map(|c| c.elemento)
                .collect();
        }
        let inyectables = if p.modo == Modo::Hook {
            superan_filtro_dinamico(&filas, p.hook)
        } else {
            filas.iter().map(|f| f.memoria.id.valor()).collect()
        };
        entradas.push(medir(caso, &filas, p, &inyectables));
    }
    Ok(Resultado {
        agregado: agregar(&entradas, p),
        entradas,
    })
}
