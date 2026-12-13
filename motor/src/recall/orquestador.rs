//! El recall de punta a punta (porte de `Retrieval.recall` y del corredor `SCORING_STAGES` de
//! `src/core/ScoringPipeline.js`). Este módulo es el dueño del ORDEN; cada etapa sigue en su
//! módulo y aquí solo se encadena:
//!
//! 1. resolver la llamada ([`super::llamada`]) con el dial autorregulado que guarda la base;
//! 2. pedir el vector de la consulta a quien embebe ([`FuenteDeConsulta`]);
//! 3. leer del almacén el pool del KNN, los vecinos de lesson (dual), el rango léxico (RRF) y el
//!    corpus del blanqueo;
//! 4. puntuar el pool ([`super::puntuacion`], con la similitud blanqueada si toca);
//! 5. umbral → piso adaptativo → reordenado → profundidad automática;
//! 6. expansión por entidad → expansión semántica;
//! 7. cadena de supersesión.
//!
//! El motor NO escribe la exposición: no sabe qué se servirá. La cuenta quien sirve, sobre lo que
//! entrega ([`super::refresco::refrescar_servidas`], D-730).
//!
//! Sin reloj ni entorno propios: el «ahora» llega como parámetro y el entorno resuelto en
//! [`EntornoRecall`]. Sin SQL: todo se pide al almacén. Lo que Node tragaba en silencio (léxico o
//! blanqueo que fallan, dial ilegible, anexo sin vector) sigue degradando igual, pero contado en
//! [`AvisosRecall`].
//!
//! Puerta pública: [`recuperar`], [`FuenteDeConsulta`] y [`VectorFijo`].

mod filas;
#[cfg(test)]
mod pruebas;

use super::blanqueo::{producto_escalar, Blanqueo};
use super::cadenas::cadena_si_participa;
use super::expansion::{
    expandir_por_entidad, expandir_semantica, CanalPrimario, ContextoExpansion,
};
use super::llamada::Llamada;
use super::opciones::{EntornoRecall, OpcionesRecall};
use super::pata_negra::{etapa_profundidad, AjustesDeProfundidad, SalidaDeProfundidad};
use super::piso_adaptativo::{aplicar_corte_relativo, aplicar_piso_adaptativo, ConId};
use super::profundidad_auto::EstadoPersistido;
use super::puntuacion::{puntuar_pool, AjustesPuntuacion, CanalDual, CanalRrf};
use super::recencia::AnclaDeRecencia;
use super::reordenado::reordenar;
use super::respuesta::{AvisosRecall, FilaRecall, RespuestaRecall};
use super::rrf::rangos_por_posicion;
use super::umbral::filtrar_por_umbral;
use crate::almacen::id::IdMemoria;
use crate::almacen::recuperacion::{candidatos, rango_lexico, vectores_de_activas, Candidato};
use crate::almacen::{meta, Almacen, Espacio, Lectura};
use crate::compat_js::analizar_flotante_js;
use crate::embeddings::proveedor::ProveedorEmbebedor;
use crate::embeddings::Embebedor;
use crate::error::{ErrorAlmacen, ErrorEmbeddings, ErrorRecall};
use filas::{Competidor, FilaDelPool};
use std::collections::{HashMap, HashSet};

/// Clave de `corpus_meta` del dial `alfa` que aprende el regulador de la profundidad.
pub const CLAVE_ALFA_PERSISTIDO: &str = "auto_depth_alpha";

/// Quien da el vector de la consulta. El recall no carga modelos: el demonio enchufa el embebedor
/// real y las pruebas (o una herramienta que recupera varias veces con la misma consulta, como el
/// intercalado de dos brazos) un vector ya calculado.
pub trait FuenteDeConsulta {
    /// El vector de `texto` como CONSULTA.
    ///
    /// # Errors
    ///
    /// El del embebedor.
    fn vector_de_consulta(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings>;
}

impl FuenteDeConsulta for Embebedor {
    fn vector_de_consulta(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        self.embeber_consulta(texto, None)
    }
}

/// El embebedor del demonio, con la instrucción de su configuración (`embedQuery`).
impl FuenteDeConsulta for ProveedorEmbebedor {
    fn vector_de_consulta(&self, texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        self.embeber_consulta(texto)
    }
}

/// Un vector ya calculado; ignora el texto.
#[derive(Debug, Clone, Copy)]
pub struct VectorFijo<'a>(pub &'a [f32]);

impl FuenteDeConsulta for VectorFijo<'_> {
    fn vector_de_consulta(&self, _texto: &str) -> Result<Vec<f32>, ErrorEmbeddings> {
        Ok(self.0.to_vec())
    }
}

/// Vectores del corpus activo por id, en el orden del almacén (lo que pide el blanqueo).
type Corpus = Vec<(IdMemoria, Vec<f32>)>;

/// Lo que se lee del almacén para el ranking. Los canales que pueden fallar sin tumbar el recall
/// guardan su error para que se cuente.
struct Fuentes {
    pool: Vec<Candidato>,
    leccion: HashMap<IdMemoria, f64>,
    lexico: Option<Result<Vec<IdMemoria>, ErrorAlmacen>>,
    corpus: Option<Result<Corpus, ErrorAlmacen>>,
}

fn leer_fuentes(
    l: &Lectura<'_>,
    vector: &[f32],
    ll: &Llamada<'_>,
) -> Result<Fuentes, ErrorAlmacen> {
    let pool = candidatos(l, vector, ll.vecinos, &ll.filtros)?;
    let leccion = match ll.dual {
        Some(_) => l
            .vecinos(Espacio::Lesson, vector, ll.vecinos, None)?
            .into_iter()
            .map(|v| (v.id, 1.0 - f64::from(v.distancia)))
            .collect(),
        None => HashMap::new(),
    };
    Ok(Fuentes {
        pool,
        leccion,
        lexico: ll.texto_rrf.map(|t| rango_lexico(l, t, ll.vecinos)),
        corpus: ll.blanqueo.map(|_| vectores_de_activas(l)),
    })
}

/// Similitud blanqueada de cada candidato del pool que está en el corpus activo (las supersedidas
/// que entren con `include_superseded` se quedan con el coseno crudo, como en Node).
fn similitudes_blanqueadas(
    corpus: Corpus,
    componentes: usize,
    consulta: &[f32],
    pool: &[Candidato],
) -> HashMap<IdMemoria, f64> {
    let (ids, vectores): (Vec<IdMemoria>, Vec<Vec<f32>>) = corpus.into_iter().unzip();
    let b = Blanqueo::calcular(consulta.len(), &vectores, componentes);
    let blanca = b.aplicar(consulta);
    let posicion: HashMap<IdMemoria, usize> =
        ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    pool.iter()
        .filter_map(|c| {
            let i = *posicion.get(&c.memoria.id)?;
            Some((
                c.memoria.id,
                producto_escalar(&blanca, &b.aplicar(vectores.get(i)?)),
            ))
        })
        .collect()
}

/// Fila del primario a partir de la del pool (con los canales que reescribió la profundidad).
fn fila_primaria(
    f: &FilaDelPool,
    canales: Option<super::pata_negra::CanalesProfundos>,
) -> FilaRecall {
    let (rrf, rango_lexico) = match canales {
        Some(c) => (Some(c.rrf), c.rango_lexico),
        None => (f.p.rrf, f.p.rango_lexico),
    };
    FilaRecall {
        memoria: f.c.candidato.memoria.clone(),
        distancia: Some(f64::from(f.c.candidato.distancia)),
        similitud: Some(f.c.similitud),
        sim_leccion: f.p.sim_leccion,
        recencia: Some(f.p.recencia),
        rrf,
        rango_lexico,
        puntuacion: Some(f.p.puntuacion),
        reforzado: f.p.reforzado,
        alcance: None,
        puente: None,
        en_top_k_primario: None,
        cadena: None,
    }
}

/// `Retrieval.recall` entero: ver el orden en la cabecera del módulo. `consulta` es el texto que se
/// embebe; el del canal léxico va en `opciones.texto` (en Node, `query_text`, aparte).
///
/// # Errors
///
/// [`ErrorRecall::Opcion`] si una opción no es válida (antes de embeber nada),
/// [`ErrorRecall::Consulta`] si falla el embebedor y [`ErrorRecall::Almacen`] si falla la base
/// (incluida una consulta de dimensión distinta a la del almacén).
pub fn recuperar<F: FuenteDeConsulta + ?Sized>(
    almacen: &mut Almacen,
    fuente: &F,
    consulta: &str,
    opciones: &OpcionesRecall,
    entorno: &EntornoRecall,
    ahora: i64,
) -> Result<RespuestaRecall, ErrorRecall> {
    let mut avisos = AvisosRecall::default();
    let (dial, dimension) =
        almacen.leer(|l| Ok((meta::leer(l, CLAVE_ALFA_PERSISTIDO), l.dimension())))?;
    let dial = dial.unwrap_or_else(|_| {
        avisos.alfa_persistido_ilegible = true;
        None
    });
    let persistido = EstadoPersistido {
        alfa: dial
            .map(|t| analizar_flotante_js(&t))
            .filter(|a| a.is_finite()),
        relax: None,
    };
    let ll = Llamada::resolver(opciones, entorno, &persistido, dimension)?;
    let vector = fuente.vector_de_consulta(consulta)?;

    // Ranking: fuentes, puntuación y etapas hasta la profundidad automática.
    let fuentes = almacen.leer(|l| leer_fuentes(l, &vector, &ll))?;
    let lexico = match fuentes.lexico {
        Some(Ok(ids)) => ids,
        Some(Err(_)) => {
            avisos.lexico_rrf_fallido = true;
            Vec::new()
        }
        None => Vec::new(),
    };
    let blanqueadas = match (ll.blanqueo, fuentes.corpus) {
        (Some(k), Some(Ok(corpus))) => similitudes_blanqueadas(corpus, k, &vector, &fuentes.pool),
        (_, Some(Err(_))) => {
            avisos.blanqueo_fallido = true;
            HashMap::new()
        }
        _ => HashMap::new(),
    };
    let competidores: Vec<Competidor> = fuentes
        .pool
        .into_iter()
        .map(|candidato| Competidor {
            similitud: blanqueadas
                .get(&candidato.memoria.id)
                .copied()
                .unwrap_or_else(|| candidato.similitud()),
            candidato,
        })
        .collect();
    let rangos_lexicos = rangos_por_posicion(lexico);
    let puntuaciones = puntuar_pool(
        &competidores,
        &AjustesPuntuacion {
            ahora_ms: ahora as f64,
            ancla: AnclaDeRecencia::desde_desacople(ll.desacople),
            pesos: ll.pesos,
            dual: ll.dual.map(|ajustes| CanalDual {
                ajustes,
                similitudes_leccion: &fuentes.leccion,
            }),
            rrf: ll.texto_rrf.map(|_| CanalRrf {
                k: ll.k_rrf,
                rangos_lexicos: &rangos_lexicos,
            }),
            refuerzo: ll.refuerzo.as_ref(),
        },
    );
    let mapped: Vec<FilaDelPool> = competidores
        .into_iter()
        .zip(puntuaciones)
        .map(|(c, p)| FilaDelPool { c, p })
        .collect();
    // Orden: umbral, corte relativo y piso adaptativo. El corte va ANTES del piso para que el
    // relleno de «escasa» no devuelva lo que el corte acaba de descartar.
    // Las etapas trabajan sobre referencias al pool: sin esto cada una clonaba las filas enteras
    // (con su `Memoria`) hasta tres veces por petición.
    let en_pool: Vec<&FilaDelPool> = mapped.iter().collect();
    let mut filtrados = aplicar_piso_adaptativo(
        &aplicar_corte_relativo(&filtrar_por_umbral(&en_pool, ll.umbral), ll.corte_relativo),
        ll.adaptativo.as_ref(),
    );
    reordenar(&mut filtrados, &ll.criterio);
    let etapa = etapa_profundidad(
        &mapped,
        filtrados.len(),
        &AjustesDeProfundidad {
            config: &ll.profundidad,
            elegible: ll.profundidad_elegible,
            umbral: ll.umbral,
            k_rrf: ll.k_rrf,
            top_k: ll.top_k,
        },
        || almacen.leer(|l| rango_lexico(l, ll.texto.unwrap_or(""), ll.vecinos)),
    );
    avisos.lexico_profundidad_fallido = etapa.lexico_fallido;
    // Al disparar, Node reescribe RRF y rango léxico de CADA fila del pool (son los mismos objetos),
    // también de las que salen por la red de seguridad.
    let posicion: HashMap<i64, usize> = mapped
        .iter()
        .enumerate()
        .map(|(i, f)| (f.id(), i))
        .collect();
    // Sin canales reescritos (índice ausente) la fila conserva los suyos: degrada en vez de entrar
    // en pánico si la invariante «todo id de `mapped` está en `posicion`» llegara a romperse.
    let canales = |f: &FilaDelPool| {
        let i = *posicion.get(&f.id())?;
        etapa.canales.as_ref()?.get(i).copied()
    };
    let mut filas: Vec<FilaRecall> = match &etapa.salida {
        SalidaDeProfundidad::PataNegra(indices) => indices
            .iter()
            .map(|&i| fila_primaria(&mapped[i], canales(&mapped[i])))
            .collect(),
        SalidaDeProfundidad::TopK => filtrados
            .iter()
            .take(ll.top_k.get())
            .map(|f| fila_primaria(f, canales(f)))
            .collect(),
    };

    // Sin refresco por exposición: el motor no sabe qué se servirá (el reranker recorta el pool,
    // el juez intercala dos brazos, el canario no sirve nada). Lo cuenta quien sirve, con
    // `refresco::refrescar_servidas` sobre lo que de verdad entrega (D-730).
    let primario: Vec<IdMemoria> = filas.iter().map(|f| f.memoria.id).collect();
    #[cfg(test)]
    if opciones.refresco != Some(false) && !primario.is_empty() {
        super::refresco::como_node::anotar_motor(&primario, ahora, ll.desacople);
    }

    // Expansiones: el primario lleva su canal si alguna actúa; los anexos van detrás.
    if ll.expansion.alguna() {
        let canal = CanalPrimario::de_rrf(ll.texto_rrf.is_some()).como_texto();
        for f in &mut filas {
            f.alcance = Some(canal);
        }
    }
    let top_primario: HashSet<IdMemoria> = filtrados
        .iter()
        .take(ll.expansion.solape)
        .map(|f| f.c.candidato.memoria.id)
        .collect();
    let contexto = ContextoExpansion {
        consulta: &vector,
        filtros: &ll.filtros,
        ajustes: &ll.expansion,
        top_primario: &top_primario,
    };
    let anexos = almacen.leer(|l| {
        let mut anexos = expandir_por_entidad(l, &primario, &contexto)?;
        let presentes: Vec<IdMemoria> = primario
            .iter()
            .copied()
            .chain(anexos.iter().map(|a| a.memoria.id))
            .collect();
        anexos.extend(expandir_semantica(l, &primario, &presentes, &contexto)?);
        Ok(anexos)
    })?;
    avisos.anexos_sin_vector = anexos.iter().filter(|a| a.similitud.is_none()).count();
    filas.extend(anexos.into_iter().map(|a| FilaRecall {
        distancia: a.similitud.map(|s| 1.0 - s),
        similitud: a.similitud,
        alcance: Some(a.puente.alcance()),
        en_top_k_primario: Some(a.en_top_k_primario),
        puente: Some(a.puente),
        memoria: a.memoria,
        sim_leccion: None,
        recencia: None,
        rrf: None,
        rango_lexico: None,
        puntuacion: None,
        reforzado: false,
        cadena: None,
    }));

    // Cadena de supersesión de todo lo devuelto.
    almacen.leer(|l| {
        for f in &mut filas {
            f.cadena = cadena_si_participa(l, &f.memoria)?;
        }
        Ok(())
    })?;
    Ok(RespuestaRecall {
        filas,
        profundidad: etapa.meta,
        avisos,
    })
}
