//! Los modos de evaluación (`--mode`) y las opciones de recall de cada uno (porte de
//! `VALID_MODES`, `buildRecallOpts`, `applyDynamicThreshold` y la resolución de la configuración
//! del hook de `bin/eval.js`).
//!
//! Cada modo es un camino de recuperación con su PROPIA línea base: el de `hook` es el espejo del
//! recall que sirve el hook de turno (misma configuración canónica de los diales del hook, mismos
//! umbrales orgánicos del embebedor activo), de modo que el banco mide el ranking que el usuario
//! recibe y no un camino de laboratorio. Los diales los resuelve su dueño (`catalogo::diales`) y
//! los umbrales orgánicos el suyo (`recall::anclajes`); aquí solo se piden.
//!
//! Puerta pública: [`Modo`], [`ConfigHook`], [`resolver_hook`], [`opciones_de_recall`] y
//! [`superan_filtro_dinamico`].

use std::collections::HashSet;
use std::path::Path;

use crate::catalogo::diales::resolver;
use crate::config::Config;
use crate::json::{objeto, Objeto, Valor};
use crate::recall::anclajes::diales_del_hook;
use crate::recall::FilaRecall;
use crate::vocabulario::topic_boost::{detectar_topics_activos, OpcionesBoost};

/// Camino de recuperación que se mide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modo {
    /// Similitud pura, umbral 0: el ranking histórico.
    Pure,
    /// El camino del hook de turno (pesos, umbral del hook, refuerzo por topic).
    Hook,
    /// Fusión z-normalizada de los espacios de trigger y lesson.
    Dual,
    /// Coseno más BM25 por fusión de rangos.
    Rrf,
    /// Compuerta por banda de similitud con RRF/BM25 desempatando dentro de la banda.
    Banded,
    /// Similitud recalculada en el espacio sin sus componentes principales.
    Whiten,
}

impl Modo {
    /// El modo que nombra `--mode`; `None` si no existe.
    pub fn analizar(texto: &str) -> Option<Modo> {
        match texto {
            "pure" => Some(Modo::Pure),
            "hook" => Some(Modo::Hook),
            "dual" => Some(Modo::Dual),
            "rrf" => Some(Modo::Rrf),
            "banded" => Some(Modo::Banded),
            "whiten" => Some(Modo::Whiten),
            _ => None,
        }
    }

    /// Su nombre en la línea de órdenes, en el informe y en la línea base.
    pub fn nombre(self) -> &'static str {
        match self {
            Modo::Pure => "pure",
            Modo::Hook => "hook",
            Modo::Dual => "dual",
            Modo::Rrf => "rrf",
            Modo::Banded => "banded",
            Modo::Whiten => "whiten",
        }
    }

    /// Fichero de su línea base (el de `pure` conserva el nombre histórico).
    pub fn fichero_linea_base(self) -> &'static str {
        match self {
            Modo::Pure => "golden-baseline.json",
            Modo::Hook => "golden-baseline.hook.json",
            Modo::Dual => "golden-baseline.dual.json",
            Modo::Rrf => "golden-baseline.rrf.json",
            Modo::Banded => "golden-baseline.banded.json",
            Modo::Whiten => "golden-baseline.whiten.json",
        }
    }
}

/// La configuración del hook que usa el banco: la canónica de los diales con los umbrales
/// orgánicos del backend activo si el entorno no los fija.
#[derive(Debug, Clone)]
pub struct ConfigHook {
    /// Umbral de inyección (`threshold`).
    pub umbral: f64,
    /// Candidatos que pide el hook (`top_k`).
    pub top_k: f64,
    /// Cuántos «fuertes» activan el filtro dinámico (`strong_n`).
    pub fuertes_n: f64,
    /// Similitud desde la que un resultado es «fuerte» (`strong_thr`).
    pub umbral_fuerte: f64,
    /// Con filtro activo, se descarta lo que no llega a esto (`noise_thr`).
    pub umbral_ruido: f64,
    /// Lo que suma el refuerzo por topic (`topic_boost_delta`).
    pub delta_topic: f64,
    /// Parámetros de la detección léxica de topics activos.
    pub boost: OpcionesBoost,
}

/// Número de un dial resuelto; los diales siempre salen numéricos de `resolver`, y uno ausente es
/// un esquema roto que se trata como error y no se rellena con un valor inventado.
fn dial(resuelto: &Objeto, nombre: &str) -> Result<f64, String> {
    resuelto
        .obtener(nombre)
        .and_then(Valor::como_numero)
        .ok_or_else(|| format!("el dial `{nombre}` del hook no es un número"))
}

/// Resuelve la configuración del hook. `dir_datos` es la carpeta de anclajes del embebedor, que
/// aporta los umbrales orgánicos: solo mandan si el entorno no define el dial (un override
/// explícito gana siempre, y una variable vacía cuenta como definida).
///
/// # Errors
/// El mensaje de un dial inválido en el entorno.
pub fn resolver_hook(config: &Config, dir_datos: Option<&Path>) -> Result<ConfigHook, String> {
    let canonica = resolver(|k| config.texto(k).map(str::to_owned)).map_err(|e| e.to_string())?;
    let organicos = dir_datos.and_then(|d| diales_del_hook(config, d));
    let elegir = |variable: &str, organico: Option<f64>, canonico: f64| match (
        config.texto(variable),
        organico,
    ) {
        (None, Some(o)) => o,
        _ => canonico,
    };
    Ok(ConfigHook {
        umbral: elegir(
            "MCP_MEMORY_HOOK_THRESHOLD",
            organicos.map(|o| o.umbral),
            dial(&canonica, "threshold")?,
        ),
        top_k: dial(&canonica, "top_k")?,
        fuertes_n: dial(&canonica, "strong_n")?,
        umbral_fuerte: elegir(
            "MCP_MEMORY_HOOK_STRONG_THR",
            organicos.map(|o| o.umbral_fuerte),
            dial(&canonica, "strong_thr")?,
        ),
        umbral_ruido: elegir(
            "MCP_MEMORY_HOOK_NOISE_THR",
            organicos.map(|o| o.umbral_ruido),
            dial(&canonica, "noise_thr")?,
        ),
        delta_topic: dial(&canonica, "topic_boost_delta")?,
        boost: OpcionesBoost {
            longitud_minima: dial(&canonica, "topic_boost_min_len")? as usize,
            razon_frecuencia_maxima: dial(&canonica, "topic_boost_max_df_ratio")?,
            coincidencias_minimas: dial(&canonica, "topic_boost_min_matches")? as usize,
        },
    })
}

/// Opciones de `recall` (con la forma del objeto `options` de Node) de un modo para una consulta.
///
/// - `topics`: los topics del corpus, solo para el modo `hook` (detección léxica de los activos).
/// - `candidatos`: cuántos pide a `recall` (`--fetch`), salvo `hook`, que usa el `top_k` del hook.
/// - `peso_leccion`: `lesson_weight` del modo `dual`.
///
/// Todos llevan `refresh: false` — el banco no puede contaminar `last_recalled_at` ni
/// `recall_count` del corpus que mide — y el modo `hook` es la única divergencia deliberada del
/// recall real en eso.
pub fn opciones_de_recall(
    modo: Modo,
    consulta: &str,
    hook: &ConfigHook,
    topics: &[String],
    candidatos: usize,
    peso_leccion: f64,
) -> Objeto {
    let numero = |n: f64| Valor::Numero(n);
    let mut o = Objeto::new();
    if modo == Modo::Hook {
        o.insertar("top_k", numero(hook.top_k));
        o.insertar("threshold", numero(hook.umbral));
        o.insertar("order_by", Valor::Texto("similarity".to_owned()));
        // Pesos vacíos: `recall` lee ENGRAM_ALPHA/BETA/GAMMA o sus valores por defecto.
        o.insertar("weights", Valor::Objeto(Objeto::new()));
        o.insertar("refresh", Valor::Booleano(false));
        let refs: Vec<&str> = topics.iter().map(String::as_str).collect();
        let activos = detectar_topics_activos(consulta, &refs, &hook.boost);
        if !activos.is_empty() {
            o.insertar(
                "topic_boost",
                objeto([
                    (
                        "topics",
                        Valor::Lista(activos.into_iter().map(|a| Valor::Texto(a.topic)).collect()),
                    ),
                    ("delta", numero(hook.delta_topic)),
                ]),
            );
        }
        return o;
    }
    o.insertar("top_k", numero(candidatos as f64));
    o.insertar("threshold", numero(0.0));
    o.insertar("refresh", Valor::Booleano(false));
    let texto = || Valor::Texto(consulta.to_owned());
    match modo {
        Modo::Dual => o.insertar("dual", objeto([("lesson_weight", numero(peso_leccion))])),
        Modo::Rrf => {
            o.insertar("rrf", Valor::Booleano(true));
            o.insertar("query_text", texto());
        }
        Modo::Banded => {
            o.insertar("rrf", Valor::Booleano(true));
            o.insertar("query_text", texto());
            o.insertar("banded", Valor::Booleano(true));
        }
        Modo::Whiten => o.insertar("whiten", Valor::Booleano(true)),
        // `pure`: ranking puro sin cortar ni mutar el corpus. `hook` ya volvió arriba.
        Modo::Pure | Modo::Hook => {}
    }
    o
}

/// Ids que SOBREVIVEN al filtro dinámico del hook (lo que de verdad se inyecta): con al menos
/// `fuertes_n` resultados fuertes se descarta lo que no llega al umbral de ruido; con menos se
/// deja todo, para preservar el sustrato creativo del ruido. El desempate por fecha del hook no se
/// replica: solo reordena empates casi exactos y no cambia QUÉ se inyecta, que es lo que mide.
pub fn superan_filtro_dinamico(filas: &[FilaRecall], hook: &ConfigHook) -> HashSet<i64> {
    let sim = |f: &FilaRecall| f.similitud.unwrap_or(0.0);
    let fuertes = filas
        .iter()
        .filter(|f| sim(f) >= hook.umbral_fuerte)
        .count() as f64;
    filas
        .iter()
        .filter(|f| fuertes < hook.fuertes_n || sim(f) >= hook.umbral_ruido)
        .map(|f| f.memoria.id.valor())
        .collect()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn hook() -> ConfigHook {
        ConfigHook {
            umbral: 0.78,
            top_k: 10.0,
            fuertes_n: 3.0,
            umbral_fuerte: 0.85,
            umbral_ruido: 0.8,
            delta_topic: 0.04,
            boost: OpcionesBoost::default(),
        }
    }

    #[test]
    fn los_modos_se_nombran_y_se_leen_igual() {
        for m in [
            Modo::Pure,
            Modo::Hook,
            Modo::Dual,
            Modo::Rrf,
            Modo::Banded,
            Modo::Whiten,
        ] {
            assert_eq!(Modo::analizar(m.nombre()), Some(m));
        }
        assert_eq!(Modo::analizar("otro"), None);
    }

    #[test]
    fn cada_modo_pide_lo_suyo() {
        let h = hook();
        let o = opciones_de_recall(Modo::Banded, "q", &h, &[], 12, 0.4);
        assert_eq!(o.obtener("top_k"), Some(&Valor::Numero(12.0)));
        assert_eq!(o.obtener("banded"), Some(&Valor::Booleano(true)));
        assert_eq!(o.obtener("refresh"), Some(&Valor::Booleano(false)));
        let d = opciones_de_recall(Modo::Dual, "q", &h, &[], 5, 0.25);
        assert_eq!(
            d.obtener("dual").and_then(|v| v.campo("lesson_weight")),
            Some(&Valor::Numero(0.25))
        );
        // El hook ignora `candidatos` y usa el `top_k` y el umbral del hook.
        let k = opciones_de_recall(Modo::Hook, "q", &h, &[], 99, 0.4);
        assert_eq!(k.obtener("top_k"), Some(&Valor::Numero(10.0)));
        assert_eq!(k.obtener("threshold"), Some(&Valor::Numero(0.78)));
        assert!(k.obtener("weights").is_some());
    }
}
