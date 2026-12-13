//! Profundidad automática del recall, «pide ancho, destila a diez pata negra» (porte de
//! `src/auto-depth.js`). Sin LLM y sin gasto de tokens.
//!
//! Modelo: cuando una consulta es DIFUSA (nadie coincide fuerte arriba: el TECHO de similitud del
//! resultado es bajo) la evidencia-puente suele estar profunda en el ranking. Entonces el motor
//! trae un pool amplio (~100) y lo reordena con una señal que el coseno crudo no ve, devolviendo
//! todo lo que supere un corte de calidad RELATIVO al líder de cada consulta (`alfa` por el mejor
//! RRF del propio resultado), sin tope superior ni relleno. Con cero «pata negra» queda la red de
//! seguridad: el `top_k` normal por coseno.
//!
//! Este módulo solo decide CUÁNDO disparar (puro, comprobable); el reordenado lo ejecuta el
//! recall, que tiene la base de datos.
//!
//! Activación a prueba de fallos (convenio del proyecto): APAGADA sin la variable de entorno, de
//! modo que las pruebas y los clones nuevos son idénticos al comportamiento previo; el instalador
//! siembra `ENGRAM_AUTO_DEPTH=1` y es reversible con `=0`. El juez es la telemetría de uso real
//! del canario, no el banco dorado (que mide recall@k y no premia «devolver los 25 excelentes»).
//!
//! Puerta pública: [`resolver_config_profundidad`], [`techo_de_similitud`],
//! [`decidir_profundidad_auto`] y las constantes `*_PREDETERMINADO`.

#[cfg(test)]
use super::piso_adaptativo::ConId;
use super::piso_adaptativo::ConProximidad;
use crate::compat_js::es_entero_js;
use crate::config::Config;

/// Techo de similitud por debajo del cual la consulta es DIFUSA (escala qwen). Provisional del
/// banco dorado v2.1 (difícil ~0,54, fácil ~0,65). NO es absoluto entre embebedores.
pub const SIM_PREDETERMINADA: f64 = 0.60;
/// Tamaño del pool ampliado: donde el banco dorado sitúa el grueso de la evidencia-puente. El
/// sobre-fetch del KNN no cuesta tokens: la salida la fija el corte `alfa`, no el pool.
pub const POOL_PREDETERMINADO: f64 = 100.0;
/// Corte de calidad RELATIVO al líder: entra todo con RRF mayor o igual que `alfa` por el mejor
/// RRF del resultado. Con relax 0,5 da recall 0,713 con 5,0 devueltos frente a 0,706 con 7,2 de
/// «bajar el umbral», así que bate a esa alternativa en recall Y en tokens.
pub const ALFA_PREDETERMINADO: f64 = 0.85;
/// Piso de coseno del rescate como FACTOR del umbral (`suelo = umbral * relax`): bajarlo deja que
/// el RRF rescate evidencia de coseno bajo pero léxico fuerte.
pub const RELAX_PREDETERMINADO: f64 = 0.5;

/// Ajustes de profundidad que el llamador fija en una llamada concreta (equivalen a
/// `options.auto_depth*`). `None` es «sin fijar»; un valor no finito se trata como sin fijar, como
/// el `Number.isFinite` de Node.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OpcionesProfundidad {
    /// Enciende o apaga explícitamente (p. ej. `false` en banco y evaluación).
    pub activa: Option<bool>,
    /// Techo de similitud de la consulta difusa.
    pub sim: Option<f64>,
    /// Tamaño del pool; solo vale un entero positivo.
    pub pool: Option<f64>,
    /// Corte de calidad relativo.
    pub alfa: Option<f64>,
    /// Factor del piso de coseno.
    pub relax: Option<f64>,
}

/// Estado autorregulado que el lazo aprende del uso y guarda en la base (`corpus_meta`); lo lee
/// quien llama y se lo pasa a [`resolver_config_profundidad`].
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct EstadoPersistido {
    /// Corte de calidad aprendido.
    pub alfa: Option<f64>,
    /// Factor del piso de coseno aprendido.
    pub relax: Option<f64>,
}

/// Configuración efectiva de la profundidad automática.
///
/// Los números son `f64` (el `Number` de JavaScript) a propósito: una variable de entorno con
/// basura da `NaN` en Node y aquí también, y con `NaN` la comparación del techo nunca dispara.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConfigProfundidad {
    /// ¿Está encendida?
    pub activa: bool,
    /// Techo de similitud por debajo del cual la consulta es difusa.
    pub sim: f64,
    /// Tamaño del pool ampliado.
    pub pool: f64,
    /// Corte de calidad relativo al líder.
    pub alfa: f64,
    /// Factor del piso de coseno del rescate.
    pub relax: f64,
}

impl ConfigProfundidad {
    /// Vecinos que pide la profundidad encendida, como entero para `recall::pool`
    /// (`Math.max(fetchLimit, pool)` de `Retrieval.js:427`).
    ///
    /// Un pool cero o negativo no cambia nada en Node (el `max` se queda con el otro valor) y aquí
    /// da 0. Un `NaN` (basura en `ENGRAM_AUTO_DEPTH_POOL`) hacía que Node pidiera `k = NaN` y
    /// devolviera un recall vacío: aquí vale el valor por defecto del catálogo (divergencia D-90).
    pub fn vecinos_del_pool(&self) -> usize {
        if self.pool.is_nan() {
            POOL_PREDETERMINADO as usize
        } else if self.pool <= 0.0 {
            0
        } else {
            // Entero por construcción (opción entera o `parseInt`); `as` satura los enormes.
            self.pool as usize
        }
    }
}

/// Configuración efectiva: el ajuste de la llamada manda sobre el entorno y este sobre el valor
/// por defecto. Para `alfa` y `relax` el orden es: ajuste explícito, valor PERSISTIDO
/// (autorregulado), entorno, defecto; así el override manual gana, pero en su ausencia manda el
/// dial que el lazo ha aprendido para ESTE corpus.
pub fn resolver_config_profundidad(
    opciones: &OpcionesProfundidad,
    config: &Config,
    persistido: &EstadoPersistido,
) -> ConfigProfundidad {
    let finito = |x: Option<f64>| x.filter(|v| v.is_finite());
    // Por el lector único (D-731): lo que el catálogo no admite vale el de por defecto.
    let del_entorno = |clave: &str, defecto: f64| config.numero(clave).unwrap_or(defecto);
    let activa = opciones
        .activa
        .unwrap_or_else(|| matches!(config.texto("ENGRAM_AUTO_DEPTH"), Some("1") | Some("true")));
    let sim = finito(opciones.sim)
        .unwrap_or_else(|| del_entorno("ENGRAM_AUTO_DEPTH_SIM", SIM_PREDETERMINADA));
    let pool = opciones
        .pool
        .filter(|p| es_entero_js(*p) && *p > 0.0)
        .unwrap_or_else(|| del_entorno("ENGRAM_AUTO_DEPTH_POOL", POOL_PREDETERMINADO));
    let alfa = finito(opciones.alfa)
        .or_else(|| finito(persistido.alfa))
        .unwrap_or_else(|| del_entorno("ENGRAM_AUTO_DEPTH_ALPHA", ALFA_PREDETERMINADO));
    let relax = finito(opciones.relax)
        .or_else(|| finito(persistido.relax))
        .unwrap_or_else(|| del_entorno("ENGRAM_AUTO_DEPTH_RELAX", RELAX_PREDETERMINADO));
    ConfigProfundidad {
        activa,
        sim,
        pool,
        alfa,
        relax,
    }
}

/// El TECHO de similitud de un conjunto de candidatos (la mayor similitud): techo alto = hay
/// ganador (fácil); techo bajo = nadie destaca (difusa). 0 si no hay candidatos o ninguno supera
/// el 0.
pub fn techo_de_similitud<T: ConProximidad>(filtrados: &[T]) -> f64 {
    let mut techo = 0.0_f64;
    for c in filtrados {
        if c.similitud() > techo {
            techo = c.similitud();
        }
    }
    techo
}

/// Resultado de [`decidir_profundidad_auto`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecisionProfundidad {
    /// ¿Debe reordenarse el pool por la consulta difusa?
    pub disparada: bool,
    /// Techo de similitud medido.
    pub techo: f64,
}

/// ¿Debe dispararse la profundidad automática? Solo si está encendida, NO hay piso adaptativo
/// (intención opuesta: ahorrar), hay candidatos y el techo es menor que `sim`. No cambia `top_k`:
/// el reordenado lo hace quien llama sobre el pool ya traído.
pub fn decidir_profundidad_auto<T: ConProximidad>(
    filtrados: &[T],
    config: &ConfigProfundidad,
    adaptativo_activo: bool,
) -> DecisionProfundidad {
    let techo = techo_de_similitud(filtrados);
    let disparada =
        config.activa && !adaptativo_activo && !filtrados.is_empty() && techo < config.sim;
    DecisionProfundidad { disparada, techo }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[derive(Clone)]
    struct C(f64);
    impl ConId for C {
        fn id(&self) -> i64 {
            0
        }
    }
    impl ConProximidad for C {
        fn similitud(&self) -> f64 {
            self.0
        }
        fn sim_leccion(&self) -> Option<f64> {
            None
        }
    }

    #[test]
    fn apagada_sin_entorno_y_encendida_con_el() {
        let apagada = resolver_config_profundidad(
            &OpcionesProfundidad::default(),
            &Config::desde_pares([("X", "1")]),
            &EstadoPersistido::default(),
        );
        assert!(!apagada.activa);
        let encendida = resolver_config_profundidad(
            &OpcionesProfundidad::default(),
            &Config::desde_pares([
                ("ENGRAM_AUTO_DEPTH", "true"),
                ("ENGRAM_AUTO_DEPTH_SIM", "0.7"),
            ]),
            &EstadoPersistido::default(),
        );
        assert!(encendida.activa);
        assert_eq!(encendida.sim, 0.7);
    }

    #[test]
    fn vecinos_del_pool_sin_basura() {
        let con = |pool: f64| {
            ConfigProfundidad {
                activa: true,
                sim: 0.6,
                pool,
                alfa: 0.85,
                relax: 0.5,
            }
            .vecinos_del_pool()
        };
        assert_eq!(con(300.0), 300);
        assert_eq!(con(0.0), 0);
        assert_eq!(con(-5.0), 0);
        assert_eq!(con(f64::NAN), 100);
    }

    #[test]
    fn dispara_con_techo_bajo() {
        let cfg = ConfigProfundidad {
            activa: true,
            sim: 0.6,
            pool: 100.0,
            alfa: 0.85,
            relax: 0.5,
        };
        let d = decidir_profundidad_auto(&[C(0.4), C(0.5)], &cfg, false);
        assert!(d.disparada);
        assert_eq!(d.techo, 0.5);
        assert!(!decidir_profundidad_auto(&[C(0.9)], &cfg, false).disparada);
        assert!(!decidir_profundidad_auto(&[C(0.4)], &cfg, true).disparada);
    }
}
