//! Entradas del recall: las opciones de una llamada (`options` de `Retrieval.recall`) con tipo y ya
//! validadas en su forma por quien las recibe (la herramienta, el hook), y el entorno del recall
//! resuelto UNA vez a partir del dueño de la configuración.
//!
//! Lo que vive aquí es la LECTURA del entorno que es del recall (valores por defecto de `top_k` y
//! del umbral, interruptores de las palancas, pesos y constantes de la fusión); la mezcla de cada
//! opción con su variable la hace [`super::llamada`], y las palancas que tienen dueño propio
//! (expansiones, profundidad automática, pool, componentes del blanqueo) resuelven su variable en
//! su módulo con el [`Config`] que este entorno guarda.
//!
//! Interruptores (RRF, bandas, blanqueo, desacople): reglas de `Config::booleano`, igual que el
//! panel (Node exigía el literal `1`).
//!
//! Números del entorno: todos por el lector único (`Config::numero`), con el tipo y el
//! rango del catálogo. Lo que no admite vale lo que valdría sin la variable: `MCP_MEMORY_DEFAULT_TOP_K`
//! 15, `MCP_MEMORY_DEFAULT_THRESHOLD` el orgánico o 0,55, y los pesos, la `K` del RRF, el ancho de
//! banda y la pendiente dual su valor por defecto. Node vaciaba el recall con un `top_k` raro y
//! arrastraba `NaN` en los demás.
//!
//! La traducción del objeto `options` de Node a [`OpcionesRecall`] vive en el submódulo `js`
//! ([`OpcionesRecall::desde_js`]).
//!
//! Puerta pública: [`OpcionesRecall`], [`PesosParciales`], [`PeticionRefuerzo`],
//! [`OpcionesDuales`] y [`EntornoRecall`].

mod js;

use super::dual::K_SIGMOIDE_PREDETERMINADA;
use super::expansion::OpcionesExpansion;
use super::pool::{resolver_pool_del_reordenado, TOP_K_PREDETERMINADO};
use super::profundidad_auto::OpcionesProfundidad;
use super::reordenado::ANCHO_DE_BANDA_PREDETERMINADO;
use super::rrf::K_RRF_PREDETERMINADA;
use super::umbral::UMBRAL_PREDETERMINADO;
use super::umbrales_organicos::Umbrales;
use crate::almacen::recuperacion::FiltrosRecall;
use crate::config::Config;
use crate::json::Valor;
use std::num::NonZeroUsize;

/// Pesos de la puntuación combinada que fija la llamada (`weights`); el que falte sale del entorno
/// o del valor por defecto.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PesosParciales {
    /// `alpha`, recencia.
    pub alfa: Option<f64>,
    /// `beta`, importancia.
    pub beta: Option<f64>,
    /// `gamma`, similitud.
    pub gamma: Option<f64>,
    /// `delta`, utilidad demostrada.
    pub delta: Option<f64>,
}

/// `topic_boost`: los topics activos (sin normalizar) y el delta.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PeticionRefuerzo {
    /// Topics activos.
    pub topics: Vec<String>,
    /// Lo que se suma; sin él, 0,04.
    pub delta: Option<f64>,
}

/// `dual`: pesos de cada espacio y fusión.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpcionesDuales {
    /// `lesson_weight`.
    pub peso_leccion: Option<f64>,
    /// `trigger_weight`.
    pub peso_trigger: Option<f64>,
    /// `fusion` (`convex`; cualquier otra cosa es la z-sigmoide).
    pub fusion: Option<String>,
}

/// Opciones de una llamada. `None` (o `false` en los interruptores) es «sin fijar»: decide el
/// entorno o el valor por defecto.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpcionesRecall {
    /// `top_k`.
    pub top_k: Option<NonZeroUsize>,
    /// `threshold`.
    pub umbral: Option<f64>,
    /// `relative_cut` (interna, no está en el esquema de la herramienta): descartar lo que quede
    /// más de esta distancia por debajo del MEJOR resultado. La pone la herramienta `recall` cuando
    /// hay umbrales orgánicos y el llamante no fijó su propio `threshold`; ver
    /// [`super::piso_adaptativo::aplicar_corte_relativo`].
    pub corte_relativo: Option<f64>,
    /// `adaptive` tal cual llega (`true` u objeto): se valida aquí, porque su estricto por defecto
    /// sale de los umbrales orgánicos del entorno.
    pub adaptativo: Option<Valor>,
    /// `sector`.
    pub sector: Option<String>,
    /// `topic`.
    pub topic: Option<String>,
    /// `project_scope`.
    pub project_scope: Option<String>,
    /// `include_superseded`.
    pub incluir_supersedidas: bool,
    /// `created_after` (ms, inclusivo).
    pub creada_desde: Option<f64>,
    /// `created_before` (ms, inclusivo).
    pub creada_hasta: Option<f64>,
    /// `order_by` (se valida contra la lista cerrada).
    pub orden: Option<String>,
    /// `weights`: presente, enciende la puntuación combinada aunque no fije ningún peso.
    pub pesos: Option<PesosParciales>,
    /// `topic_boost`.
    pub refuerzo: Option<PeticionRefuerzo>,
    /// `dual`.
    pub dual: Option<OpcionesDuales>,
    /// `refresh`: solo `Some(false)` lo apaga.
    pub refresco: Option<bool>,
    /// `decouple_recency`.
    pub desacoplar_recencia: Option<bool>,
    /// `rrf === true`.
    pub rrf: bool,
    /// `query_text`: texto del canal léxico (RRF y profundidad automática).
    pub texto: Option<String>,
    /// `banded === true`.
    pub bandas: bool,
    /// `whiten === true`.
    pub blanqueo: bool,
    /// `whiten_k`.
    pub componentes_blanqueo: Option<f64>,
    /// `expand_entities`, `expand_semantic`, `expand_limit`, `expand_seeds`, `overlap_k`.
    pub expansion: OpcionesExpansion,
    /// `auto_depth*`.
    pub profundidad: OpcionesProfundidad,
}

impl OpcionesRecall {
    /// Los filtros duros de la llamada.
    pub fn filtros(&self) -> FiltrosRecall<'_> {
        FiltrosRecall {
            sector: self.sector.as_deref(),
            topic: self.topic.as_deref(),
            project_scope: self.project_scope.as_deref(),
            incluir_supersedidas: self.incluir_supersedidas,
            creada_desde: self.creada_desde,
            creada_hasta: self.creada_hasta,
        }
    }
}

/// Pesos que fija el entorno (`ENGRAM_{ALPHA,BETA,GAMMA,DELTA}`), con `parseFloat`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PesosDelEntorno {
    /// `ENGRAM_ALPHA`.
    pub alfa: Option<f64>,
    /// `ENGRAM_BETA`.
    pub beta: Option<f64>,
    /// `ENGRAM_GAMMA`.
    pub gamma: Option<f64>,
    /// `ENGRAM_DELTA`.
    pub delta: Option<f64>,
}

/// Entorno del recall, resuelto una vez (al arrancar quien atiende los recalls).
#[derive(Debug, Clone)]
pub struct EntornoRecall {
    config: Config,
    organicos: Option<Umbrales>,
    top_k: NonZeroUsize,
    umbral: f64,
    pesos: PesosDelEntorno,
    k_sigmoide: f64,
    rrf: bool,
    k_rrf: f64,
    bandas: bool,
    ancho_banda: f64,
    blanqueo: bool,
    desacople: bool,
    pool_del_reordenado: usize,
}

/// Un número del entorno por el lector único ([`Config::numero`]): ausente, vacío o no
/// admitido por el catálogo (tipo o rango) es `None` y rige el valor por defecto de quien lee.
fn flotante(config: &Config, clave: &str) -> Option<f64> {
    config.numero(clave)
}

impl EntornoRecall {
    /// Resuelve el entorno de `config`. `organicos` son los umbrales orgánicos del embebedor activo
    /// si están encendidos (`recall::anclajes::umbrales_organicos`): los lee quien arranca, que
    /// sabe dónde están los anclajes.
    pub fn nuevo(config: Config, organicos: Option<Umbrales>) -> EntornoRecall {
        let top_k = flotante(&config, "MCP_MEMORY_DEFAULT_TOP_K")
            .and_then(|n| NonZeroUsize::new(n as usize))
            .unwrap_or(NonZeroUsize::MIN.saturating_add(TOP_K_PREDETERMINADO - 1));
        let umbral = flotante(&config, "MCP_MEMORY_DEFAULT_THRESHOLD")
            .or(organicos.map(|u| u.recall.base))
            .unwrap_or(UMBRAL_PREDETERMINADO);
        EntornoRecall {
            top_k,
            umbral,
            pesos: PesosDelEntorno {
                alfa: flotante(&config, "ENGRAM_ALPHA"),
                beta: flotante(&config, "ENGRAM_BETA"),
                gamma: flotante(&config, "ENGRAM_GAMMA"),
                delta: flotante(&config, "ENGRAM_DELTA"),
            },
            k_sigmoide: flotante(&config, "ENGRAM_DUAL_SIGMOID_K")
                .unwrap_or(K_SIGMOIDE_PREDETERMINADA),
            rrf: config.booleano("ENGRAM_RRF", false),
            k_rrf: flotante(&config, "ENGRAM_RRF_K").unwrap_or(K_RRF_PREDETERMINADA),
            bandas: config.booleano("ENGRAM_BANDED", false),
            ancho_banda: flotante(&config, "ENGRAM_BAND").unwrap_or(ANCHO_DE_BANDA_PREDETERMINADO),
            blanqueo: config.booleano("ENGRAM_WHITEN", false),
            desacople: config.booleano("ENGRAM_DECOUPLE_RECENCY", false),
            pool_del_reordenado: resolver_pool_del_reordenado(&config),
            organicos,
            config,
        }
    }

    /// La configuración, para las palancas que resuelven su variable en su propio módulo.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Umbrales orgánicos, si están encendidos.
    pub fn organicos(&self) -> Option<&Umbrales> {
        self.organicos.as_ref()
    }

    /// `top_k` sin opción.
    pub fn top_k(&self) -> NonZeroUsize {
        self.top_k
    }

    /// Umbral sin opción.
    pub fn umbral(&self) -> f64 {
        self.umbral
    }

    /// Pesos del entorno.
    pub fn pesos(&self) -> PesosDelEntorno {
        self.pesos
    }

    /// Pendiente de la z-sigmoide dual.
    pub fn k_sigmoide(&self) -> f64 {
        self.k_sigmoide
    }

    /// `ENGRAM_RRF=1`.
    pub fn rrf(&self) -> bool {
        self.rrf
    }

    /// `K` del RRF (también la de la profundidad automática).
    pub fn k_rrf(&self) -> f64 {
        self.k_rrf
    }

    /// `ENGRAM_BANDED=1`.
    pub fn bandas(&self) -> bool {
        self.bandas
    }

    /// Ancho de banda del reordenado por bandas.
    pub fn ancho_banda(&self) -> f64 {
        self.ancho_banda
    }

    /// `ENGRAM_WHITEN=1`.
    pub fn blanqueo(&self) -> bool {
        self.blanqueo
    }

    /// `ENGRAM_DECOUPLE_RECENCY` encendida.
    pub fn desacople(&self) -> bool {
        self.desacople
    }

    /// El desacople que rige una llamada: el de sus opciones (`decouple_recency`) o, si no lo
    /// piden, el del entorno. Una sola regla para el ranking (el ancla de la recencia) y para el
    /// refresco de lo servido, que deben coincidir.
    pub fn desacople_de(&self, o: &OpcionesRecall) -> bool {
        o.desacoplar_recencia.unwrap_or(self.desacople)
    }

    /// Vecinos que se piden cuando el orden depende de algo más que la similitud.
    pub fn pool_del_reordenado(&self) -> usize {
        self.pool_del_reordenado
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn entorno(pares: &[(&str, &str)]) -> EntornoRecall {
        EntornoRecall::nuevo(Config::desde_pares(pares.iter().copied()), None)
    }

    #[test]
    fn defectos_y_basura_del_top_k_y_del_umbral() {
        let e = entorno(&[]);
        assert_eq!((e.top_k().get(), e.umbral()), (15, 0.55));
        for basura in ["abc", "0", "-3", ""] {
            let e = entorno(&[
                ("MCP_MEMORY_DEFAULT_TOP_K", basura),
                ("MCP_MEMORY_DEFAULT_THRESHOLD", "abc"),
            ]);
            assert_eq!((e.top_k().get(), e.umbral()), (15, 0.55), "{basura}");
        }
        // `"7.9"` (no es entero) y `"0.4x"` no cuentan por su prefijo.
        let e = entorno(&[
            ("MCP_MEMORY_DEFAULT_TOP_K", "7.9"),
            ("MCP_MEMORY_DEFAULT_THRESHOLD", "0.4x"),
        ]);
        assert_eq!((e.top_k().get(), e.umbral()), (15, 0.55));
        let e = entorno(&[
            ("MCP_MEMORY_DEFAULT_TOP_K", "7"),
            ("MCP_MEMORY_DEFAULT_THRESHOLD", "0,4"),
        ]);
        assert_eq!((e.top_k().get(), e.umbral()), (7, 0.4));
    }

    #[test]
    fn interruptores_con_la_regla_comun_de_booleanos() {
        // Los tres que antes exigían el literal `1` aceptan ya lo que el panel enseña
        // (auditoría 09/12, M9-06): `true`, `TRUE` y espacios alrededor.
        let e = entorno(&[
            ("ENGRAM_RRF", "true"),
            ("ENGRAM_BANDED", " 1 "),
            ("ENGRAM_WHITEN", "TRUE"),
            ("ENGRAM_DECOUPLE_RECENCY", "true"),
            ("ENGRAM_ALPHA", "x"),
        ]);
        assert!(e.rrf() && e.bandas() && e.desacople() && e.blanqueo());
        let apagado = entorno(&[("ENGRAM_RRF", "on"), ("ENGRAM_WHITEN", "0")]);
        assert!(!apagado.rrf() && !apagado.blanqueo());
        // Un peso que no es número no es `NaN`: es como si faltara.
        assert!(e.pesos().alfa.is_none() && e.pesos().beta.is_none());
    }
}
