//! El objeto `options` de Node (`Retrieval.recall(vector, options)`) convertido en
//! [`OpcionesRecall`]: la UNICA traducción de las opciones de JavaScript a las del motor. La usan la
//! herramienta `recall` (sus argumentos, mezclados con los brazos de un experimento, son un objeto de
//! Node) y las pruebas contra el oráculo, que serializan el `options` real.
//!
//! Cada clave se lee con la semántica de Node para los tipos que admite su esquema: los interruptores
//! con `=== true` (o `!== false` el refresco), los filtros de texto si son texto (un texto vacío no
//! filtra, lo decide el almacén), `weights` y `dual` si son verdaderos para JavaScript, los números
//! como números (los que exigen entero o rango los valida su dueño). Un tipo AJENO al esquema cuenta
//! como «sin fijar»: Node lo coaccionaba de formas que no se replican (la herramienta rechaza antes
//! los que importan; ver `herramientas::recall`).
//!
//! `top_k` (D-90): solo un entero de 1 o más; cero, negativo, fraccionario o no finito cuenta como
//! sin fijar (Node devolvía una lista vacía, truncada o el pool entero).

use super::{OpcionesDuales, OpcionesRecall, PesosParciales, PeticionRefuerzo};
use crate::compat_js::{a_cadena_js, es_entero_js, es_verdadero_js};
use crate::json::{Objeto, Valor};
use crate::recall::expansion::OpcionesExpansion;
use crate::recall::profundidad_auto::OpcionesProfundidad;
use std::num::NonZeroUsize;

fn numero(o: &Objeto, k: &str) -> Option<f64> {
    o.obtener(k).and_then(Valor::como_numero)
}

fn texto(o: &Objeto, k: &str) -> Option<String> {
    o.obtener(k).and_then(Valor::como_texto).map(str::to_string)
}

fn booleano(o: &Objeto, k: &str) -> Option<bool> {
    o.obtener(k).and_then(Valor::como_booleano)
}

/// `options[k] === true`.
fn verdadero(o: &Objeto, k: &str) -> bool {
    booleano(o, k) == Some(true)
}

/// El valor de `k` si es verdadero para JavaScript (`if (options.k)`).
fn si_verdadero<'a>(o: &'a Objeto, k: &str) -> Option<&'a Valor> {
    o.obtener(k).filter(|v| es_verdadero_js(v))
}

/// Campo numérico de un valor que puede no ser objeto (`x.alpha` de un `true` es `undefined`).
fn numero_de(v: &Valor, k: &str) -> Option<f64> {
    v.campo(k).and_then(Valor::como_numero)
}

impl OpcionesRecall {
    /// Las opciones de un objeto `options` de Node (ver la cabecera del módulo).
    pub fn desde_js(o: &Objeto) -> OpcionesRecall {
        OpcionesRecall {
            top_k: numero(o, "top_k")
                .filter(|n| es_entero_js(*n) && *n >= 1.0)
                .and_then(|n| NonZeroUsize::new(n as usize)),
            umbral: numero(o, "threshold"),
            // Una distancia negativa o no finita no es un corte: se ignora como un `threshold` basura.
            corte_relativo: numero(o, "relative_cut").filter(|c| c.is_finite() && *c >= 0.0),
            adaptativo: o.obtener("adaptive").cloned(),
            sector: texto(o, "sector"),
            topic: texto(o, "topic"),
            project_scope: texto(o, "project_scope"),
            incluir_supersedidas: verdadero(o, "include_superseded"),
            creada_desde: numero(o, "created_after"),
            creada_hasta: numero(o, "created_before"),
            // `?? 'similarity'` y después `ALLOWED_ORDERS.has`: otro tipo llega como su texto y
            // el dueño del orden lo rechaza con el mensaje de Node.
            orden: match o.obtener("order_by") {
                None | Some(Valor::Nulo) => None,
                Some(Valor::Texto(t)) => Some(t.clone()),
                Some(otro) => Some(a_cadena_js(otro)),
            },
            pesos: si_verdadero(o, "weights").map(|w| PesosParciales {
                alfa: numero_de(w, "alpha"),
                beta: numero_de(w, "beta"),
                gamma: numero_de(w, "gamma"),
                delta: numero_de(w, "delta"),
            }),
            refuerzo: si_verdadero(o, "topic_boost").map(|t| PeticionRefuerzo {
                // `topics.map(normalizeTopic).filter(Boolean)`: `null` se cae y el resto pasa por
                // `String(x)` antes de normalizar.
                topics: t
                    .campo("topics")
                    .and_then(Valor::como_lista)
                    .unwrap_or(&[])
                    .iter()
                    .filter(|v| !v.es_nulo())
                    .map(|v| match v {
                        Valor::Texto(s) => s.clone(),
                        otro => a_cadena_js(otro),
                    })
                    .collect(),
                delta: numero_de(t, "delta"),
            }),
            dual: si_verdadero(o, "dual").map(|d| OpcionesDuales {
                peso_leccion: numero_de(d, "lesson_weight"),
                peso_trigger: numero_de(d, "trigger_weight"),
                fusion: d
                    .campo("fusion")
                    .and_then(Valor::como_texto)
                    .map(str::to_string),
            }),
            refresco: booleano(o, "refresh"),
            desacoplar_recencia: booleano(o, "decouple_recency"),
            rrf: verdadero(o, "rrf"),
            texto: texto(o, "query_text"),
            bandas: verdadero(o, "banded"),
            blanqueo: verdadero(o, "whiten"),
            componentes_blanqueo: numero(o, "whiten_k"),
            expansion: OpcionesExpansion {
                entidades: booleano(o, "expand_entities"),
                semantica: booleano(o, "expand_semantic"),
                limite: numero(o, "expand_limit"),
                semillas: numero(o, "expand_seeds"),
                solape: numero(o, "overlap_k"),
            },
            profundidad: OpcionesProfundidad {
                activa: booleano(o, "auto_depth"),
                sim: numero(o, "auto_depth_sim"),
                pool: numero(o, "auto_depth_pool"),
                alfa: numero(o, "auto_depth_alpha"),
                relax: numero(o, "auto_depth_relax"),
            },
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    fn de(t: &str) -> OpcionesRecall {
        OpcionesRecall::desde_js(leer(t).unwrap().como_objeto().unwrap())
    }

    #[test]
    fn top_k_solo_entero_positivo() {
        assert_eq!(de(r#"{"top_k":7}"#).top_k.map(NonZeroUsize::get), Some(7));
        for basura in ["0", "-1", "2.5", "\"5\"", "null", "true"] {
            assert_eq!(
                de(&format!(r#"{{"top_k":{basura}}}"#)).top_k,
                None,
                "{basura}"
            );
        }
    }

    #[test]
    fn interruptores_y_textos_como_node() {
        let o = de(
            r#"{"include_superseded":"si","order_by":5,"weights":null,"dual":{},"refresh":0,
                "topic_boost":{"topics":["A b",null,7],"delta":"x"},"sector":3}"#,
        );
        assert!(!o.incluir_supersedidas && o.pesos.is_none() && o.dual.is_some());
        assert_eq!(o.orden.as_deref(), Some("5"));
        assert_eq!(o.refresco, None);
        assert_eq!(o.sector, None);
        let r = o.refuerzo.unwrap();
        assert_eq!(r.topics, vec!["A b".to_string(), "7".to_string()]);
        assert_eq!(r.delta, None);
    }
}
