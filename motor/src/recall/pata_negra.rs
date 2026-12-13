//! Aplicación de la profundidad automática en el recall (porte de `stageAutoDepth`,
//! `ScoringPipeline.js:97-151`). Cuándo dispara lo decide [`super::profundidad_auto`]; aquí se
//! ejecuta lo que pasa después.
//!
//! Si la consulta es DIFUSA, el POOL AMPLIO (antes del umbral) se reordena por RRF del coseno y del
//! léxico BM25 y salen los «pata negra»: doble confirmación (acierto léxico Y coseno mayor o igual
//! que `umbral · relax`), con un corte relativo al líder (`rrf ≥ alfa · mejor`), sin tope ni
//! relleno. Sin ninguno, red de seguridad: el `top_k` normal. Si no dispara, también el `top_k`.
//!
//! Rangos: el coseno es la posición en el pool; el léxico se RENUMERA dentro del pool (los aciertos
//! de FTS fuera de él no cuentan), a diferencia del RRF del recall, que usa la posición absoluta en
//! FTS (candidato a divergencia anotado en `MIGRACION.md`). Al disparar, Node reescribe `rrf_score`
//! y `lex_rank` de TODAS las filas del pool, también las que salen por la red de seguridad: por eso
//! la etapa devuelve los canales de cada fila del pool.
//!
//! Puerta pública: [`profundidad_elegible`], [`etapa_profundidad`], [`AjustesDeProfundidad`],
//! [`EtapaProfundidad`], [`SalidaDeProfundidad`], [`CanalesProfundos`], [`MetaProfundidad`] y
//! [`ModoProfundidad`].

use super::piso_adaptativo::ConProximidad;
use super::profundidad_auto::{decidir_profundidad_auto, ConfigProfundidad};
use super::rrf::{puntuacion_rrf, rangos_por_posicion};
use crate::almacen::id::IdMemoria;
use crate::compat_js::{a_fijo_js, analizar_flotante_js, ordenar_js, recortar_js};
use crate::json::{Objeto, Valor};
use std::collections::HashSet;
use std::num::NonZeroUsize;

/// ¿Puede actuar la profundidad automática en esta llamada? Encendida, sin reordenado (con él, el
/// pool ya es amplio y el orden es otro), sin piso adaptativo (intención opuesta: ahorrar) y con
/// texto de consulta que no esté en blanco (sin texto no hay canal léxico).
pub fn profundidad_elegible(
    config: &ConfigProfundidad,
    reordena: bool,
    adaptativo: bool,
    texto_consulta: Option<&str>,
) -> bool {
    config.activa
        && !reordena
        && !adaptativo
        && texto_consulta.is_some_and(|t| !recortar_js(t).is_empty())
}

/// Lo que fija quien orquesta para la etapa.
#[derive(Debug, Clone, Copy)]
pub struct AjustesDeProfundidad<'a> {
    /// Configuración resuelta.
    pub config: &'a ConfigProfundidad,
    /// Resultado de [`profundidad_elegible`].
    pub elegible: bool,
    /// Umbral ordinario del recall (el piso del rescate es `umbral · relax`).
    pub umbral: f64,
    /// `K` del RRF (`ENGRAM_RRF_K`; número de JavaScript sin validar, como en el recall).
    pub k_rrf: f64,
    /// Resultados de la red de seguridad.
    pub top_k: NonZeroUsize,
}

/// RRF y rango léxico renumerado de una fila del pool tras disparar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanalesProfundos {
    /// `1/(K + rango coseno) + 1/(K + rango léxico)`.
    pub rrf: f64,
    /// Posición entre los aciertos léxicos que están en el pool.
    pub rango_lexico: Option<NonZeroUsize>,
}

/// Qué sale de la etapa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SalidaDeProfundidad {
    /// Los pata negra: índices del POOL, por RRF descendente.
    PataNegra(Vec<usize>),
    /// Los primeros `top_k` de los candidatos ya filtrados y reordenados.
    TopK,
}

/// Modo de un disparo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModoProfundidad {
    /// Hubo doble confirmación.
    PataNegra,
    /// Ninguna: red de seguridad del `top_k`.
    RedDeSeguridad,
}

impl ModoProfundidad {
    /// Texto que registra el canario.
    pub fn como_texto(self) -> &'static str {
        match self {
            ModoProfundidad::PataNegra => "patanegra",
            ModoProfundidad::RedDeSeguridad => "fallback-topk",
        }
    }
}

/// Telemetría de la etapa (`ctx.autoDepthMeta`), solo si era elegible. El techo va redondeado a 4
/// decimales como en Node (`+ceilSim.toFixed(4)`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MetaProfundidad {
    /// Elegible pero la consulta no era difusa.
    NoDisparada {
        /// Techo de similitud del pool.
        techo: f64,
        /// Techo de corte configurado.
        sim_corte: f64,
    },
    /// Disparó.
    Disparada {
        /// Pata negra o red de seguridad.
        modo: ModoProfundidad,
        /// Resultados devueltos.
        n: usize,
        /// Candidatos con doble confirmación.
        n_confirmados: usize,
        /// Techo de similitud del pool.
        techo: f64,
        /// Techo de corte configurado.
        sim_corte: f64,
        /// Corte relativo al líder.
        alfa: f64,
        /// Tamaño del pool amplio.
        pool: usize,
    },
}

impl MetaProfundidad {
    /// El objeto de Node, con sus claves y en su orden.
    pub fn a_json(&self) -> Valor {
        let mut o = Objeto::new();
        match *self {
            MetaProfundidad::NoDisparada { techo, sim_corte } => {
                o.insertar("fired", Valor::Booleano(false));
                o.insertar("ceil_sim", Valor::Numero(techo));
                o.insertar("sim_cut", Valor::Numero(sim_corte));
            }
            MetaProfundidad::Disparada {
                modo,
                n,
                n_confirmados,
                techo,
                sim_corte,
                alfa,
                pool,
            } => {
                o.insertar("fired", Valor::Booleano(true));
                o.insertar("mode", Valor::Texto(modo.como_texto().to_string()));
                o.insertar("n", Valor::Numero(n as f64));
                o.insertar("n_confirmed", Valor::Numero(n_confirmados as f64));
                o.insertar("ceil_sim", Valor::Numero(techo));
                o.insertar("sim_cut", Valor::Numero(sim_corte));
                o.insertar("alpha", Valor::Numero(alfa));
                o.insertar("pool", Valor::Numero(pool as f64));
            }
        }
        Valor::Objeto(o)
    }
}

/// Resultado de la etapa.
#[derive(Debug, Clone, PartialEq)]
pub struct EtapaProfundidad {
    /// Qué se devuelve.
    pub salida: SalidaDeProfundidad,
    /// Canales de cada fila del pool, en su orden, solo si disparó.
    pub canales: Option<Vec<CanalesProfundos>>,
    /// Telemetría, solo si era elegible.
    pub meta: Option<MetaProfundidad>,
    /// La consulta léxica falló y se siguió sin confirmación léxica (Node se lo traga; aquí queda
    /// a la vista para que quien orquesta lo registre).
    pub lexico_fallido: bool,
}

/// `+x.toFixed(4)`.
fn a_cuatro_decimales(x: f64) -> f64 {
    analizar_flotante_js(&a_fijo_js(x, 4))
}

/// Ejecuta la etapa sobre el POOL AMPLIO (`pool`, antes del umbral, en el orden del KNN) con
/// `filtrados` candidatos ya filtrados y reordenados. `lexico` da los ids en orden BM25 (como mucho
/// el tamaño del pool pedido) y solo se llama si dispara; si falla se sigue sin confirmación
/// léxica, como en Node.
pub fn etapa_profundidad<T: ConProximidad, E>(
    pool: &[T],
    filtrados: usize,
    a: &AjustesDeProfundidad<'_>,
    lexico: impl FnOnce() -> Result<Vec<IdMemoria>, E>,
) -> EtapaProfundidad {
    let n_top_k = filtrados.min(a.top_k.get());
    if !a.elegible {
        return EtapaProfundidad {
            salida: SalidaDeProfundidad::TopK,
            canales: None,
            meta: None,
            lexico_fallido: false,
        };
    }
    let decision = decidir_profundidad_auto(pool, a.config, false);
    let techo = a_cuatro_decimales(decision.techo);
    if !decision.disparada {
        return EtapaProfundidad {
            salida: SalidaDeProfundidad::TopK,
            canales: None,
            meta: Some(MetaProfundidad::NoDisparada {
                techo,
                sim_corte: a.config.sim,
            }),
            lexico_fallido: false,
        };
    }
    let (aciertos, lexico_fallido) = match lexico() {
        Ok(ids) => (ids, false),
        Err(_) => (Vec::new(), true),
    };
    let rangos_coseno = rangos_por_posicion(pool.iter().map(|c| c.id()));
    let en_pool: HashSet<i64> = rangos_coseno.keys().copied().collect();
    let rangos_lexicos = rangos_por_posicion(
        aciertos
            .iter()
            .map(|id| id.valor())
            .filter(|id| en_pool.contains(id)),
    );
    let canales: Vec<CanalesProfundos> = pool
        .iter()
        .map(|c| {
            let rango_lexico = rangos_lexicos.get(&c.id()).copied();
            CanalesProfundos {
                rrf: puntuacion_rrf(a.k_rrf, rangos_coseno.get(&c.id()).copied(), rango_lexico),
                rango_lexico,
            }
        })
        .collect();
    // Doble confirmación sobre el pool amplio, por RRF descendente (el primero es el líder).
    // Invariante de los índices de aquí en adelante: `canales` se construyó con un elemento por fila
    // de `pool`, así que todo `i < pool.len()` indexa las dos listas.
    let piso = a.umbral * a.config.relax;
    let mut confirmados: Vec<usize> = (0..pool.len())
        .filter(|&i| canales[i].rango_lexico.is_some() && pool[i].similitud() >= piso)
        .collect();
    ordenar_js(&mut confirmados, |x, y| canales[*y].rrf - canales[*x].rrf);
    let corte = confirmados
        .first()
        .map(|&lider| a.config.alfa * canales[lider].rrf);
    let pata_negra: Vec<usize> = match corte {
        Some(corte) => confirmados
            .iter()
            .copied()
            .filter(|&i| canales[i].rrf >= corte)
            .collect(),
        None => Vec::new(),
    };
    let (salida, modo, n) = if pata_negra.is_empty() {
        (
            SalidaDeProfundidad::TopK,
            ModoProfundidad::RedDeSeguridad,
            n_top_k,
        )
    } else {
        let n = pata_negra.len();
        (
            SalidaDeProfundidad::PataNegra(pata_negra),
            ModoProfundidad::PataNegra,
            n,
        )
    };
    EtapaProfundidad {
        salida,
        meta: Some(MetaProfundidad::Disparada {
            modo,
            n,
            n_confirmados: confirmados.len(),
            techo,
            sim_corte: a.config.sim,
            alfa: a.config.alfa,
            pool: pool.len(),
        }),
        canales: Some(canales),
        lexico_fallido,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::recall::ConId;

    #[derive(Clone, Debug)]
    struct C(i64, f64);
    impl ConId for C {
        fn id(&self) -> i64 {
            self.0
        }
    }
    impl ConProximidad for C {
        fn similitud(&self) -> f64 {
            self.1
        }
        fn sim_leccion(&self) -> Option<f64> {
            None
        }
    }

    fn config() -> ConfigProfundidad {
        ConfigProfundidad {
            activa: true,
            sim: 0.6,
            pool: 100.0,
            alfa: 0.85,
            relax: 0.5,
        }
    }

    fn ids(v: &[i64]) -> Vec<IdMemoria> {
        v.iter().map(|&n| IdMemoria::nuevo(n).unwrap()).collect()
    }

    #[test]
    fn elegibilidad() {
        let c = config();
        assert!(profundidad_elegible(&c, false, false, Some("regar")));
        assert!(!profundidad_elegible(&c, true, false, Some("regar")));
        assert!(!profundidad_elegible(&c, false, true, Some("regar")));
        assert!(!profundidad_elegible(&c, false, false, Some(" \u{a0} ")));
        assert!(!profundidad_elegible(&c, false, false, None));
    }

    #[test]
    fn pata_negra_y_red_de_seguridad() {
        let c = config();
        let pool = vec![C(1, 0.5), C(2, 0.4), C(3, 0.1), C(4, 0.3)];
        let a = AjustesDeProfundidad {
            config: &c,
            elegible: true,
            umbral: 0.4,
            k_rrf: 60.0,
            top_k: NonZeroUsize::new(2).unwrap(),
        };
        // El 9 no está en el pool: no cuenta ni ocupa rango. El 3 no llega al piso (0,2); el 4
        // (coseno 4.º, léxico 1.º) lidera al 2 (coseno 2.º, léxico 3.º).
        let e = etapa_profundidad(&pool, 3, &a, || Ok::<_, ()>(ids(&[9, 4, 3, 2])));
        assert_eq!(e.salida, SalidaDeProfundidad::PataNegra(vec![3, 1]));
        let canales = e.canales.unwrap();
        assert_eq!(canales[3].rango_lexico.map(|r| r.get()), Some(1));
        assert_eq!(canales[0].rango_lexico, None);
        assert_eq!(canales[3].rrf, 1.0 / 64.0 + 1.0 / 61.0);
        let sin_lexico = etapa_profundidad(&pool, 3, &a, || Err::<Vec<IdMemoria>, _>(()));
        assert_eq!(sin_lexico.salida, SalidaDeProfundidad::TopK);
        assert!(sin_lexico.lexico_fallido);
        assert_eq!(
            sin_lexico
                .meta
                .map(|m| m.a_json().campo("n").and_then(Valor::como_numero)),
            Some(Some(2.0))
        );
    }
}
