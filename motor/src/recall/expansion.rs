//! Expansiones del recall: tras el ranking primario se anexan, como SECCIÓN APARTE, vecinos que
//! comparten entidad con las semillas (`stageEntityExpansion`) o que están unidos a ellas por una
//! arista semántica trigger-trigger (`stageSemanticExpansion`), de `ScoringPipeline.js:185-417`, y
//! la configuración de ambas (`Retrieval.js:309-341`).
//!
//! Los anexos no entran en el ranking ni en el refresco (van después) y llevan su puente. Las dos
//! honran los filtros duros de la llamada (sector, topic, proyecto, fechas): con alguno se piden
//! al grafo `3 · límite` vecinos, porque el grafo corta antes de que se pueda mirar el filtro. El
//! filtro es el MISMO predicado del recall, que vive en el almacén
//! (`recuperacion::filas_que_pasan`); Node lo repetía en JavaScript.
//!
//! La similitud del vecino con la consulta es el producto escalar en `f64`
//! ([`super::blanqueo::producto_escalar`], el `whitenDot` de Node, sin blanqueo) con el vector exacto
//! del almacén; Node lo hacía con el vector pasado por `vec_to_json` (6 decimales): divergencia
//! DA-2, que la prueba demuestra emulando ese redondeo.
//!
//! Puerta pública: [`resolver_expansion`], [`OpcionesExpansion`], [`AjustesExpansion`],
//! [`CanalPrimario`], [`ContextoExpansion`], [`expandir_por_entidad`], [`expandir_semantica`],
//! [`Anexo`], [`Puente`] y las constantes `*_PREDETERMINAD*`.

use super::blanqueo::producto_escalar;
use crate::almacen::grafo::{vecinos_por_entidad, vecinos_semanticos, PuntuacionVecino};
use crate::almacen::modelo::Memoria;
use crate::almacen::recuperacion::{filas_que_pasan, FiltrosRecall};
use crate::almacen::{Espacio, IdMemoria, Lectura};
use crate::compat_js::es_entero_js;
use crate::config::Config;
use crate::error::ErrorAlmacen;
use std::collections::HashSet;

/// Anexos por sección como mucho.
pub const LIMITE_PREDETERMINADO: usize = 3;
/// Semillas (primeros del ranking primario) de las que se buscan vecinos.
pub const SEMILLAS_PREDETERMINADAS: usize = 2;
/// Tramo del primario contra el que se marca `in_primary_topk`.
pub const SOLAPE_PREDETERMINADO: usize = 15;
/// Sobre-fetch con filtros duros (mismo idioma que el ×3 del pool del KNN).
pub const SOBRE_FETCH_CON_FILTROS: usize = 3;

/// Opciones de la llamada (`expand_entities`, `expand_semantic`, `expand_limit`, `expand_seeds`,
/// `overlap_k`); `None` es «sin fijar». Un `expand_semantic` que no sea booleano es «sin fijar».
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OpcionesExpansion {
    /// `expand_entities === true`.
    pub entidades: Option<bool>,
    /// `expand_semantic` (triestado).
    pub semantica: Option<bool>,
    /// `expand_limit`; solo vale un entero positivo.
    pub limite: Option<f64>,
    /// `expand_seeds`; solo vale un entero positivo.
    pub semillas: Option<f64>,
    /// `overlap_k`; solo vale un entero positivo.
    pub solape: Option<f64>,
}

/// Configuración efectiva, con enteros ya validados.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AjustesExpansion {
    /// Expansión por entidad encendida.
    pub entidades: bool,
    /// Expansión semántica encendida.
    pub semantica: bool,
    /// Anexos por sección.
    pub limite: usize,
    /// Semillas.
    pub semillas: usize,
    /// Tramo de `in_primary_topk`.
    pub solape: usize,
}

/// `Number.isInteger(x) && x > 0`.
fn entero_positivo(x: Option<f64>) -> Option<usize> {
    x.filter(|n| es_entero_js(*n) && *n > 0.0)
        .map(|n| n as usize)
}

/// `env.X ? parseInt(env.X) : defecto`, sin basura: lo que no da un entero positivo vale el
/// defecto del catálogo (D-92; Node seguía con `NaN`, 0 o negativos y vaciaba o desbordaba la
/// sección).
fn entero_del_entorno(config: &Config, clave: &str, defecto: usize) -> usize {
    config.numero(clave).map_or(defecto, |n| n as usize)
}

/// Resuelve la configuración: la opción manda sobre el entorno y este sobre el defecto. La
/// semántica es TRIESTADO: `false` la apaga aunque el instalador siembre `ENGRAM_EXPAND_SEMANTIC=1`
/// (escape por llamada y del preset `low`), `true` la enciende y sin fijar decide el entorno.
pub fn resolver_expansion(o: &OpcionesExpansion, config: &Config) -> AjustesExpansion {
    let interruptor = |clave: &str| config.booleano(clave, false);
    AjustesExpansion {
        entidades: o.entidades == Some(true) || interruptor("ENGRAM_EXPAND_ENTITIES"),
        semantica: o
            .semantica
            .unwrap_or_else(|| interruptor("ENGRAM_EXPAND_SEMANTIC")),
        limite: entero_positivo(o.limite).unwrap_or_else(|| {
            entero_del_entorno(config, "ENGRAM_EXPAND_LIMIT", LIMITE_PREDETERMINADO)
        }),
        semillas: entero_positivo(o.semillas).unwrap_or_else(|| {
            entero_del_entorno(config, "ENGRAM_EXPAND_SEEDS", SEMILLAS_PREDETERMINADAS)
        }),
        solape: entero_positivo(o.solape).unwrap_or(SOLAPE_PREDETERMINADO),
    }
}

impl AjustesExpansion {
    /// ¿Actúa alguna expansión? Entonces las filas del primario llevan su canal (`reached_by`).
    pub fn alguna(&self) -> bool {
        self.entidades || self.semantica
    }
}

/// Canal del ranking primario, que se marca en sus filas (`reached_by`) cuando alguna expansión
/// actúa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanalPrimario {
    /// Con el RRF encendido.
    Rrf,
    /// Sin él.
    Recall,
}

impl CanalPrimario {
    /// El canal según el RRF.
    pub fn de_rrf(rrf: bool) -> Self {
        if rrf {
            CanalPrimario::Rrf
        } else {
            CanalPrimario::Recall
        }
    }

    /// Texto de `reached_by`.
    pub fn como_texto(self) -> &'static str {
        match self {
            CanalPrimario::Rrf => "rrf",
            CanalPrimario::Recall => "recall",
        }
    }
}

/// Por dónde llegó un anexo.
#[derive(Debug, Clone, PartialEq)]
pub enum Puente {
    /// Comparte entidad con una semilla.
    Entidad {
        /// Entidad-puente (forma de display).
        entidad: String,
        /// Entidades compartidas.
        compartidas: i64,
        /// Peso IDF (solo en la rama IDF del grafo; en la PMI, `None`).
        idf: Option<f64>,
    },
    /// Arista semántica con una semilla.
    Semantico {
        /// Similitud de la arista.
        similitud: f64,
    },
}

impl Puente {
    /// Texto de `reached_by`.
    pub fn alcance(&self) -> &'static str {
        match self {
            Puente::Entidad { .. } => "entity_expansion",
            Puente::Semantico { .. } => "semantic_expansion",
        }
    }
}

/// Un vecino anexado.
#[derive(Debug, Clone, PartialEq)]
pub struct Anexo {
    /// Su fila.
    pub memoria: Memoria,
    /// Similitud con la consulta; `None` si no tiene vector de trigger.
    pub similitud: Option<f64>,
    /// Por dónde llegó.
    pub puente: Puente,
    /// Está en el tramo `solape` del primario filtrado (`in_primary_topk`).
    pub en_top_k_primario: bool,
}

/// Lo común a las dos expansiones de una llamada.
#[derive(Debug, Clone, Copy)]
pub struct ContextoExpansion<'a> {
    /// Vector de la consulta.
    pub consulta: &'a [f32],
    /// Filtros duros de la llamada.
    pub filtros: &'a FiltrosRecall<'a>,
    /// Configuración.
    pub ajustes: &'a AjustesExpansion,
    /// Ids del tramo `solape` de los candidatos filtrados y reordenados.
    pub top_primario: &'a HashSet<IdMemoria>,
}

impl ContextoExpansion<'_> {
    /// Vecinos que se piden al grafo.
    fn vecinos_a_pedir(&self) -> i64 {
        let n = if self.filtros.hay_filtro_de_usuario() {
            self.ajustes.limite.saturating_mul(SOBRE_FETCH_CON_FILTROS)
        } else {
            self.ajustes.limite
        };
        i64::try_from(n).unwrap_or(i64::MAX)
    }
}

/// Anexa, en el orden del grafo, los vecinos que existen y pasan los filtros duros, hasta el
/// límite.
fn anexar(
    l: &Lectura<'_>,
    vecinos: Vec<(IdMemoria, Puente)>,
    c: &ContextoExpansion<'_>,
) -> Result<Vec<Anexo>, ErrorAlmacen> {
    // El predicado de Node no mira la supersesión (los vecinos del grafo ya son activos).
    let filtros = FiltrosRecall {
        incluir_supersedidas: true,
        ..*c.filtros
    };
    let ids: Vec<IdMemoria> = vecinos.iter().map(|(id, _)| *id).collect();
    let filas = filas_que_pasan(l, &ids, &filtros)?;
    let mut anexos = Vec::new();
    for (id, puente) in vecinos {
        if anexos.len() >= c.ajustes.limite {
            break;
        }
        let Some(memoria) = filas.get(&id) else {
            continue;
        };
        anexos.push(Anexo {
            memoria: memoria.clone(),
            similitud: l
                .vector(Espacio::Trigger, id)
                .map(|v| producto_escalar(c.consulta, &v)),
            puente,
            en_top_k_primario: c.top_primario.contains(&id),
        });
    }
    Ok(anexos)
}

/// Expansión por entidad sobre el resultado primario (ids en su orden). Apagada o sin primario,
/// nada.
///
/// # Errors
///
/// El error del almacén al leer el grafo, las filas o los vectores.
pub fn expandir_por_entidad(
    l: &Lectura<'_>,
    primario: &[IdMemoria],
    c: &ContextoExpansion<'_>,
) -> Result<Vec<Anexo>, ErrorAlmacen> {
    if !c.ajustes.entidades || primario.is_empty() {
        return Ok(Vec::new());
    }
    let semillas = &primario[..primario.len().min(c.ajustes.semillas)];
    let vecinos = vecinos_por_entidad(l, semillas, Some(c.vecinos_a_pedir()), primario)?
        .into_iter()
        .map(|v| {
            let idf = match v.puntuacion {
                PuntuacionVecino::Idf(x) => Some(x),
                PuntuacionVecino::Pmi(_) => None,
            };
            let puente = Puente::Entidad {
                entidad: v.entidad_puente,
                compartidas: v.compartidas,
                idf,
            };
            (v.id, puente)
        })
        .collect();
    anexar(l, vecinos, c)
}

/// Expansión semántica. Las semillas salen SOLO del primario (no de los anexos por entidad) y se
/// excluye todo lo ya presente (`presentes`: primario y anexos por entidad). Apagada o sin
/// primario, nada.
///
/// # Errors
///
/// El error del almacén al leer el grafo, las filas o los vectores.
pub fn expandir_semantica(
    l: &Lectura<'_>,
    primario: &[IdMemoria],
    presentes: &[IdMemoria],
    c: &ContextoExpansion<'_>,
) -> Result<Vec<Anexo>, ErrorAlmacen> {
    if !c.ajustes.semantica || primario.is_empty() {
        return Ok(Vec::new());
    }
    let semillas = &primario[..primario.len().min(c.ajustes.semillas)];
    let vecinos = vecinos_semanticos(l, semillas, Some(c.vecinos_a_pedir()), presentes)?
        .into_iter()
        .map(|v| {
            (
                v.id,
                Puente::Semantico {
                    similitud: v.similitud,
                },
            )
        })
        .collect();
    anexar(l, vecinos, c)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn configuracion_triestado_y_sin_basura() {
        let vacia = Config::desde_pares([("X", "1")]);
        let por_defecto = resolver_expansion(&OpcionesExpansion::default(), &vacia);
        assert_eq!(
            por_defecto,
            AjustesExpansion {
                entidades: false,
                semantica: false,
                limite: 3,
                semillas: 2,
                solape: 15,
            }
        );
        let sembrada = Config::desde_pares([
            ("ENGRAM_EXPAND_SEMANTIC", "1"),
            ("ENGRAM_EXPAND_LIMIT", "5"),
            ("ENGRAM_EXPAND_SEEDS", "0"),
        ]);
        let a = resolver_expansion(&OpcionesExpansion::default(), &sembrada);
        assert!(a.semantica);
        assert_eq!((a.limite, a.semillas), (5, 2));
        let apagada = OpcionesExpansion {
            semantica: Some(false),
            limite: Some(2.5),
            solape: Some(4.0),
            ..OpcionesExpansion::default()
        };
        let b = resolver_expansion(&apagada, &sembrada);
        assert!(!b.semantica);
        assert_eq!((b.limite, b.solape), (5, 4));
    }

    /// Auditoría 09/12, M9-06: las dos palancas se encienden con la regla común de booleanos (el
    /// panel muestra `true` y ` 1` como encendido), no solo con el literal `1`.
    #[test]
    fn los_interruptores_aceptan_la_regla_comun_de_booleanos() {
        let c = Config::desde_pares([
            ("ENGRAM_EXPAND_ENTITIES", "true"),
            ("ENGRAM_EXPAND_SEMANTIC", " 1 "),
        ]);
        let a = resolver_expansion(&OpcionesExpansion::default(), &c);
        assert!(a.entidades && a.semantica);
        let c = Config::desde_pares([("ENGRAM_EXPAND_SEMANTIC", "on")]);
        assert!(!resolver_expansion(&OpcionesExpansion::default(), &c).semantica);
    }
}
