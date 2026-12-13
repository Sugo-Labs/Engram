//! `matchLocal` de la colmena (porte de `HiveNode.matchLocal`, `src/hive-node.js`): dado el vector
//! de la pregunta de otro nodo, los Sparks PROPIOS que se le pueden ofrecer.
//!
//! Dueño de dos reglas: (1) cuántos y con qué umbral (la configuración de [`ConfigEmparejado`]) y
//! (2) la forma exacta de lo que viaja ([`SparkCompartido`]). El gate de qué es compartible vive en
//! `almacen::recuperacion::vecinos_compartibles` (un solo dueño del SQL); aquí solo se corta por
//! similitud y se capa.
//!
//! Umbral: variable de entorno > umbral orgánico del backend activo > 0,55 (el mismo suelo que el
//! recall escala-e5). Un valor de entorno que no es número se ignora y cae al siguiente criterio,
//! igual que el resto de diales del motor (D-90); Node dejaba el `NaN`, con lo que el nodo no
//! ofrecía NUNCA nada sin avisar.
//!
//! Rango: tope y umbral se recortan al rango del catálogo (el tope, además, a lo que cabe en una
//! entrega, [`MAX_SPARKS_POR_ENTREGA`]), como hace `colmena::recall` con sus diales (D-713). Node
//! aceptaba un tope 0 o negativo (no ofrecía nada, o `slice(0, -n)`) y uno por encima de lo que el
//! receptor retiene.
//!
//! Puerta pública: [`ConfigEmparejado`], [`SparkCompartido`] y [`emparejar_local`].

use std::path::Path;

use crate::almacen::id::IdMemoria;
use crate::almacen::recuperacion::vecinos_compartibles;
use crate::almacen::transaccion::Lectura;
use crate::colmena::protocolo::MAX_SPARKS_POR_ENTREGA;
use crate::config::Config;
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Valor};
use crate::recall::anclajes::umbrales_organicos;

/// Cuántos Sparks se ofrecen por defecto (`ENGRAM_HIVE_TOP_N` sin definir).
pub const TOP_N_PREDETERMINADO: usize = 3;
/// Variable del tope de Sparks ofrecidos.
const CLAVE_TOP_N: &str = "ENGRAM_HIVE_TOP_N";
/// Variable del umbral explícito.
const CLAVE_UMBRAL: &str = "ENGRAM_HIVE_MATCH_THRESHOLD";
/// Umbral de último recurso: el suelo escala-e5 del recall.
pub const UMBRAL_PREDETERMINADO: f64 = 0.55;
/// Vecinos mínimos que se piden al índice aunque `top_n` sea pequeño: el gate cae DESPUÉS del KNN.
const HOLGURA_MINIMA: usize = 20;
/// Tope duro de `k` del índice vectorial. Node pasaba `k` tal cual y con `ENGRAM_HIVE_TOP_N`
/// altísimo reventaba en SQLite; aquí se recorta (D-141). Con el tope ya recortado a una entrega no
/// se alcanza desde el entorno; protege a quien construya la configuración a mano.
const K_MAXIMO: usize = 4096;

/// Parámetros de `matchLocal`, leídos una vez al crear el nodo (como en Node, que los fijaba en el
/// constructor).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConfigEmparejado {
    /// Tope de Sparks ofrecidos: entre el mínimo del catálogo y lo que cabe en una entrega. Nunca
    /// 0 (apagar el nodo es `ENGRAM_HIVE`, no un tope vacío) ni negativo (D-713).
    pub top_n: usize,
    /// Similitud mínima (inclusive) para ofrecer.
    pub umbral: f64,
}

impl ConfigEmparejado {
    /// Lee `ENGRAM_HIVE_TOP_N`, `ENGRAM_HIVE_MATCH_THRESHOLD` y, si no hay umbral explícito, los
    /// anclajes orgánicos de `dir_anclajes` (gateados por `ENGRAM_ORGANIC_THRESHOLDS`).
    ///
    /// Las dos variables van por el lector único ([`Config::numero`]): vacía cuenta como ausente
    /// (`process.env.X ? …` de Node), la basura (también `"5x"`) cae al valor por defecto con
    /// aviso (D-90, D-140) y un número fuera de rango se RECORTA al rango del catálogo, que lo
    /// declara así (`fueraDeRango: recortar`, D-713 y D-731).
    pub fn desde_config(config: &Config, dir_anclajes: &Path) -> Self {
        let top_n = config
            .numero(CLAVE_TOP_N)
            .unwrap_or(TOP_N_PREDETERMINADO as f64);
        let umbral = config.numero(CLAVE_UMBRAL).unwrap_or_else(|| {
            umbrales_organicos(config, dir_anclajes).map_or(UMBRAL_PREDETERMINADO, |u| u.base)
        });
        Self {
            top_n: tope_de_entrega(top_n),
            // El orgánico sale de los anclajes, no del entorno: una similitud coseno no sale de
            // [0, 1] y un umbral fuera nunca ofrecería nada o lo ofrecería todo.
            umbral: umbral.clamp(0.0, 1.0),
        }
    }

    /// Vecinos que se piden al índice: `max(top_n*4, 20)` (holgura ×4 con suelo 20) recortado al
    /// tope del índice.
    fn vecinos_a_pedir(&self) -> usize {
        self.top_n.saturating_mul(4).clamp(HOLGURA_MINIMA, K_MAXIMO)
    }
}

/// Tope de PROTOCOLO de lo que se ofrece: no más de [`MAX_SPARKS_POR_ENTREGA`], porque más es
/// trabajo que el receptor descarta al leer. El rango de la variable (1 a 20, recortado) es regla
/// del catálogo y ya llega aplicado por [`Config::numero`]; este tope es del protocolo y vive aquí.
fn tope_de_entrega(pedido: f64) -> usize {
    // `pedido` es finito y ya está en el rango del catálogo: la conversión no pierde nada.
    pedido.clamp(1.0, MAX_SPARKS_POR_ENTREGA as f64) as usize
}

/// Un Spark propio ofrecido a otro nodo: SOLO experiencia y metadatos de tránsito. `topic`,
/// `sector` y `project_scope` no salen del nodo (decisión del dueño, Spark #1018).
#[derive(Debug, Clone, PartialEq)]
pub struct SparkCompartido {
    /// Id local. NO viaja (contrato 0.6.0): al receptor no le sirve y delataría el tamaño y la edad
    /// del corpus. Se conserva para registrar la entrega servida (`hive_serves`).
    pub id: IdMemoria,
    /// Situación que dispara el recuerdo.
    pub trigger: String,
    /// Lección.
    pub lesson: String,
    /// Caso real que la respalda, si lo hay.
    pub evidence: Option<String>,
    /// Instante de creación (ms epoch).
    pub created_at: i64,
    /// Similitud con la pregunta: `1 - distancia`.
    pub sim: f64,
}

impl SparkCompartido {
    /// La forma del cable del documento de entrega: `trigger`, `lesson`, `evidence`, `created_at`,
    /// `sim`, sin `id` (3.4 de la especificación del relé: ligarlo al documento lo revelaría).
    pub fn a_json(&self) -> Valor {
        objeto([
            ("trigger", Valor::Texto(self.trigger.clone())),
            ("lesson", Valor::Texto(self.lesson.clone())),
            (
                "evidence",
                self.evidence.clone().map_or(Valor::Nulo, Valor::Texto),
            ),
            ("created_at", Valor::Numero(self.created_at as f64)),
            ("sim", Valor::Numero(self.sim)),
        ])
    }
}

/// Los Sparks propios que se ofrecen a quien preguntó con `consulta`: compartibles, con similitud
/// `>= umbral`, por similitud descendente y capados a `top_n`.
///
/// # Errors
/// [`ErrorAlmacen`] si la consulta no tiene la dimensión del corpus (`hive.matchLocal:
/// qEmbedding debe tener N dimensiones`) o falla la lectura.
pub fn emparejar_local(
    l: &Lectura<'_>,
    consulta: &[f32],
    config: &ConfigEmparejado,
) -> Result<Vec<SparkCompartido>, ErrorAlmacen> {
    let mut ofrecidos: Vec<SparkCompartido> =
        vecinos_compartibles(l, consulta, config.vecinos_a_pedir())?
            .into_iter()
            .map(|(f, distancia)| SparkCompartido {
                id: f.id,
                trigger: f.trigger,
                lesson: f.lesson,
                evidence: f.evidence,
                created_at: f.created_at,
                // `distancia` ya es la f32 exacta del índice; Node la leía como double de esa f32.
                sim: 1.0 - f64::from(distancia),
            })
            .filter(|s| s.sim >= config.umbral)
            .collect();
    ofrecidos.truncate(config.top_n);
    Ok(ofrecidos)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn con(pares: &[(&str, &str)]) -> ConfigEmparejado {
        let c = Config::desde_pares(pares.iter().copied());
        ConfigEmparejado::desde_config(&c, Path::new("no-existe"))
    }

    /// El documento de entrega (3.4) no lleva `id`: delataría el tamaño y la edad del corpus.
    #[test]
    fn el_spark_compartido_viaja_sin_id_y_con_el_orden_del_contrato() {
        let spark = SparkCompartido {
            id: IdMemoria::nuevo(7).unwrap(),
            trigger: "t".into(),
            lesson: "l".into(),
            evidence: None,
            created_at: 1_780_000_000_000,
            sim: 0.5,
        };
        assert_eq!(
            crate::json::escribir(&spark.a_json()).unwrap(),
            r#"{"trigger":"t","lesson":"l","evidence":null,"created_at":1780000000000,"sim":0.5}"#
        );
    }

    #[test]
    fn los_defectos_son_tres_y_cincuenta_y_cinco() {
        assert_eq!(
            con(&[]),
            ConfigEmparejado {
                top_n: 3,
                umbral: 0.55
            }
        );
        assert_eq!(
            con(&[
                ("ENGRAM_HIVE_TOP_N", ""),
                ("ENGRAM_HIVE_MATCH_THRESHOLD", "")
            ])
            .top_n,
            3
        );
    }

    #[test]
    fn la_basura_con_digitos_ya_no_cuenta_por_su_prefijo() {
        // D-731: Node leía `"5x"` como 5 y `"0.9z"` como 0,9; el lector único los descarta.
        let c = con(&[
            ("ENGRAM_HIVE_TOP_N", "5x"),
            ("ENGRAM_HIVE_MATCH_THRESHOLD", "0.9z"),
        ]);
        assert_eq!((c.top_n, c.umbral), (3, 0.55));
    }

    #[test]
    fn la_basura_cae_al_defecto() {
        let c = con(&[
            ("ENGRAM_HIVE_TOP_N", "abc"),
            ("ENGRAM_HIVE_MATCH_THRESHOLD", "xyz"),
        ]);
        assert_eq!((c.top_n, c.umbral), (3, 0.55));
    }

    #[test]
    fn la_holgura_tiene_suelo_y_techo() {
        let k = |n| {
            ConfigEmparejado {
                top_n: n,
                umbral: 0.0,
            }
            .vecinos_a_pedir()
        };
        // Desde el entorno `top_n` no pasa de 16, pero la estructura es pública: el techo del índice
        // protege a quien la construya a mano.
        assert_eq!((k(3), k(5), k(6), k(1)), (20, 20, 24, 20));
        assert_eq!((k(usize::MAX), k(2000)), (4096, 4096));
    }

    /// M2-09 (D-713): el tope y el umbral del entorno se recortan al rango del catálogo y el tope,
    /// además, a lo que cabe en una entrega.
    #[test]
    fn el_tope_y_el_umbral_se_recortan_al_rango() {
        let top = |v: &str| con(&[("ENGRAM_HIVE_TOP_N", v)]).top_n;
        // 0 y negativos suben al mínimo del catálogo (1): antes apagaban el nodo o recortaban del final.
        assert_eq!((top("0"), top("-1"), top("-9999")), (1, 1, 1));
        // Entre el mínimo y el techo de una entrega, tal cual.
        assert_eq!(
            (top("1"), top("5"), top("16")),
            (1, 5, MAX_SPARKS_POR_ENTREGA)
        );
        // El catálogo admite hasta 20, pero una entrega retiene 16: el techo efectivo es el menor.
        assert_eq!(
            (
                top("17"),
                top("25"),
                top("1000000"),
                top("99999999999999999999999")
            ),
            (16, 16, 16, 16)
        );
        let umbral = |v: &str| con(&[("ENGRAM_HIVE_MATCH_THRESHOLD", v)]).umbral;
        assert_eq!(
            (umbral("1.01"), umbral("5"), umbral("-0.2"), umbral("0.9")),
            (1.0, 1.0, 0.0, 0.9)
        );
        // El umbral orgánico también pasa por el recorte (misma salida que el explícito).
        assert!((0.0..=1.0).contains(&con(&[]).umbral));
    }
}
