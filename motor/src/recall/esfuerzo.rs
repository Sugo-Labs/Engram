//! Dial `effort` de la herramienta `recall` (porte de `src/effort.js`).
//!
//! Un solo parámetro que expresa CUÁNTO CONTEXTO está dispuesto a pagar el agente por este
//! recall; el motor lo traduce a los mandos finos existentes (`top_k`, `threshold`,
//! `full_limit`, `expand_entities`...). Un dial de intención es más robusto que pedir al cliente
//! que combine bien N parámetros finos (la API de Anthropic jubiló su `budget_tokens` por la
//! misma razón).
//!
//! Decisiones de diseño, vigentes:
//!
//! 1. `high` es la IDENTIDAD (preset vacío): `effort: "high"` es idéntico a omitirlo. Si fijara
//!    valores literales pisaría las variables de entorno del usuario y rompería la neutralidad;
//!    además es el valor neutro del que arrancará el mando automático.
//! 2. Precedencia: mando explícito > preset > defecto. El dial es guía suave; cualquier parámetro
//!    fino que el agente pase PISA su valor del preset.
//! 3. Un dial de GASTO nunca cambia la SEMÁNTICA: `max` enciende `expand_entities` (más
//!    alcance) pero ningún nivel toca `include_superseded`, `order_by` ni los filtros.
//!
//! La mezcla se hace sobre los ARGUMENTOS JSON de la herramienta, como Node (`{...args}` y el
//! preset solo donde `args[knob] === undefined`): un mando presente con cualquier valor, `null` o
//! un tipo ajeno incluidos, BLOQUEA el preset, y lo que signifique ese valor lo decide después quien
//! lee la opción. Mezclar mandos ya tipados perdería esa distinción (un `null` explícito sería
//! indistinguible de «sin fijar»).
//!
//! Divergencia aceptada con Node: los nombres de nivel heredados del prototipo de los objetos
//! (`"constructor"`, `"toString"`) no dan error en Node (encuentran una función sin mandos) y aquí
//! sí.
//!
//! Puerta pública: [`MandosRecall`], [`TablaDeEsfuerzo`], [`presets_predeterminados`],
//! [`presets_organicos`], [`resolver_esfuerzo`].

use super::umbrales_organicos::Umbrales;
use crate::compat_js::a_cadena_js;
use crate::error::ErrorOpcionRecall;
use crate::json::{Objeto, Valor};

/// Los mandos de `recall` que el dial gobierna. `None` = sin fijar.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MandosRecall {
    /// Máximo de resultados.
    pub top_k: Option<u32>,
    /// Similitud mínima.
    pub threshold: Option<f64>,
    /// Sparks que llegan completos (0 = todos).
    pub full_limit: Option<u32>,
    /// Pack de entidades del grafo.
    pub expand_entities: Option<bool>,
    /// Pack de vecinos semánticos.
    pub expand_semantic: Option<bool>,
    /// Reranker cross-encoder.
    pub rerank: Option<bool>,
    /// Piso adaptativo, en la forma cruda de la herramienta (`true` u objeto
    /// `{strict, target_n}`); lo valida después `normalizar_opcion_adaptativa`.
    pub adaptive: Option<Valor>,
}

impl MandosRecall {
    /// Los mandos fijados como pares `(nombre del argumento, valor JSON)`, en el orden de los
    /// presets de Node. Es la forma en que un preset se mezcla con los argumentos.
    pub fn a_objeto(&self) -> Objeto {
        let mut o = Objeto::new();
        let numero = |n: f64| Valor::Numero(n);
        let pares = [
            ("top_k", self.top_k.map(|v| numero(f64::from(v)))),
            ("threshold", self.threshold.map(numero)),
            ("full_limit", self.full_limit.map(|v| numero(f64::from(v)))),
            ("expand_entities", self.expand_entities.map(Valor::Booleano)),
            ("expand_semantic", self.expand_semantic.map(Valor::Booleano)),
            ("rerank", self.rerank.map(Valor::Booleano)),
            ("adaptive", self.adaptive.clone()),
        ];
        for (clave, valor) in pares {
            if let Some(v) = valor {
                o.insertar(clave, v);
            }
        }
        o
    }
}

/// Valor `adaptive` de un preset: el objeto `{strict, target_n}`.
fn adaptativo(estricto: f64, objetivo_n: usize) -> Valor {
    let mut o = Objeto::new();
    o.insertar("strict", Valor::Numero(estricto));
    o.insertar("target_n", Valor::Numero(objetivo_n as f64));
    Valor::Objeto(o)
}

/// Presets de los cuatro niveles del dial.
///
/// | nivel  | intención del agente                                    |
/// |--------|---------------------------------------------------------|
/// | low    | confirmar rápido si hay algo conocido (~1-2 KB)         |
/// | medium | contexto de trabajo para el turno (~4 KB)               |
/// | high   | decisión no trivial, cuadro completo (= defectos hoy)   |
/// | max    | inmersión: todo completo + pack del grafo               |
#[derive(Debug, Clone, PartialEq)]
pub struct TablaDeEsfuerzo {
    /// `low`.
    pub bajo: MandosRecall,
    /// `medium`.
    pub medio: MandosRecall,
    /// `high`: identidad, sin mandos.
    pub alto: MandosRecall,
    /// `max`.
    pub maximo: MandosRecall,
}

/// Tabla de presets por defecto (escala e5). Cambiar un valor es una decisión de diseño
/// versionada: la telemetría del bucle adaptativo registra `effort` como acción.
///
/// `low` y `medium` adoptan el piso adaptativo (barrido del banco dorado, 12/06/2026): consulta
/// densa, solo lo fuerte; escasa, `target_n` garantizados, siempre POR DEBAJO del `top_k` del
/// preset (con `target_n == top_k` el piso no haría nada). `max` no recorta (inmersión).
///
/// `low` apaga además la expansión semántica y el reranker aunque la instalación los tenga
/// sembrados: «confirmar rápido y barato» no paga la expansión ni los ~300 ms del cross-encoder.
/// Un `expand_semantic: true` o un `rerank: true` explícitos del llamador lo pisan (decisión 2).
pub fn presets_predeterminados() -> TablaDeEsfuerzo {
    TablaDeEsfuerzo {
        bajo: MandosRecall {
            top_k: Some(5),
            threshold: Some(0.65),
            full_limit: Some(2),
            expand_entities: Some(false),
            expand_semantic: Some(false),
            rerank: Some(false),
            adaptive: Some(adaptativo(0.90, 3)),
        },
        medio: MandosRecall {
            top_k: Some(10),
            threshold: Some(0.55),
            full_limit: Some(3),
            expand_entities: Some(false),
            adaptive: Some(adaptativo(0.90, 5)),
            ..MandosRecall::default()
        },
        alto: MandosRecall::default(),
        maximo: MandosRecall {
            top_k: Some(25),
            threshold: Some(0.50),
            full_limit: Some(0),
            expand_entities: Some(true),
            ..MandosRecall::default()
        },
    }
}

/// Tabla de presets con los umbrales de escala e5 sustituidos por los ORGÁNICOS del embebedor
/// activo. Solo toca lo que depende de la escala del coseno (`threshold` y `adaptive.strict`);
/// el resto es ESTRUCTURAL (intención de gasto) y se hereda intacto de
/// [`presets_predeterminados`]. `high` sigue siendo identidad y no se toca jamás.
pub fn presets_organicos(t: &Umbrales) -> TablaDeEsfuerzo {
    let base = presets_predeterminados();
    let con_escala = |mut m: MandosRecall, umbral: f64, estricto: Option<f64>| {
        m.threshold = Some(umbral);
        if let (Some(e), Some(Valor::Objeto(o))) = (estricto, m.adaptive.as_mut()) {
            o.insertar("strict", Valor::Numero(e));
        }
        m
    };
    TablaDeEsfuerzo {
        bajo: con_escala(
            base.bajo,
            t.recall.esfuerzo_bajo,
            Some(t.recall.estricto_adaptativo),
        ),
        medio: con_escala(
            base.medio,
            t.recall.esfuerzo_medio,
            Some(t.recall.estricto_adaptativo),
        ),
        alto: base.alto,
        maximo: con_escala(base.maximo, t.recall.esfuerzo_maximo, None),
    }
}

/// ¿Aplica el corte relativo al mejor resultado con este `effort`? Todos salvo `max`: es la
/// inmersión (recall amplio, admite cola de ruido) y el corte le quitaría justo lo que pide. Medido
/// en el banco dorado: con corte, `max` pasa de ~20 a ~4 resultados por consulta y pierde recall.
/// Vive junto a la tabla de presets porque es una propiedad del nivel, no de la herramienta.
pub fn esfuerzo_admite_corte_relativo(esfuerzo: Option<&Valor>) -> bool {
    !matches!(esfuerzo, Some(Valor::Texto(nivel)) if nivel == "max")
}

/// Resuelve el dial `effort` sobre los argumentos crudos de la herramienta (`resolveEffort`).
///
/// - `esfuerzo` ausente o `null`: devuelve los argumentos tal cual (no-op, cero riesgo para quien no
///   adopte el dial).
/// - Nivel válido (`low`, `medium`, `high`, `max`): copia de los argumentos con los mandos del
///   preset añadidos SOLO donde el argumento falta (decisión 2). Un argumento presente, aunque sea
///   `null` o de otro tipo, gana: así lo hace Node (`=== undefined`).
/// - Nivel desconocido: error legible con los válidos; nunca degradación silenciosa, un typo debe
///   verse. El nivel se lee como la clave de una propiedad de JavaScript (`String(effort)`): un
///   número o un booleano dan su texto en el mensaje.
///
/// Pura: no lee el entorno ni la base de datos; quien llama decide la tabla.
///
/// # Errors
///
/// [`ErrorOpcionRecall::Desconocida`] con el mensaje de Node si el nivel no existe.
pub fn resolver_esfuerzo(
    esfuerzo: Option<&Valor>,
    argumentos: &Objeto,
    presets: &TablaDeEsfuerzo,
) -> Result<Objeto, ErrorOpcionRecall> {
    let nivel = match esfuerzo {
        None | Some(Valor::Nulo) => return Ok(argumentos.clone()),
        Some(Valor::Texto(t)) => t.clone(),
        Some(otro) => a_cadena_js(otro),
    };
    let preset = match nivel.as_str() {
        "low" => &presets.bajo,
        "medium" => &presets.medio,
        "high" => &presets.alto,
        "max" => &presets.maximo,
        otro => {
            return Err(ErrorOpcionRecall::Desconocida(format!(
                "effort: valor desconocido «{otro}». Válidos: low | medium | high | max."
            )))
        }
    };
    let mut r = argumentos.clone();
    for (clave, valor) in preset.a_objeto().iter() {
        if r.obtener(clave).is_none() {
            r.insertar(clave, valor.clone());
        }
    }
    Ok(r)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn args(pares: &[(&str, Valor)]) -> Objeto {
        let mut o = Objeto::new();
        for (k, v) in pares {
            o.insertar(*k, v.clone());
        }
        o
    }

    #[test]
    fn high_es_identidad_y_el_mando_explicito_gana() {
        let t = presets_predeterminados();
        let a = args(&[
            ("top_k", Valor::Numero(8.0)),
            ("query", Valor::Texto("q".into())),
        ]);
        let nivel = |n: &str| Valor::Texto(n.to_string());
        assert_eq!(resolver_esfuerzo(Some(&nivel("high")), &a, &t).unwrap(), a);
        let r = resolver_esfuerzo(Some(&nivel("low")), &a, &t).unwrap();
        assert_eq!(r.obtener("top_k"), Some(&Valor::Numero(8.0)));
        assert_eq!(r.obtener("threshold"), Some(&Valor::Numero(0.65)));
        assert_eq!(r.obtener("full_limit"), Some(&Valor::Numero(2.0)));
        assert_eq!(resolver_esfuerzo(None, &a, &t).unwrap(), a);
        assert_eq!(resolver_esfuerzo(Some(&Valor::Nulo), &a, &t).unwrap(), a);
    }

    #[test]
    fn un_mando_presente_bloquea_el_preset_aunque_sea_null() {
        let t = presets_predeterminados();
        let a = args(&[("top_k", Valor::Nulo), ("rerank", Valor::Texto("x".into()))]);
        let r = resolver_esfuerzo(Some(&Valor::Texto("low".into())), &a, &t).unwrap();
        assert_eq!(r.obtener("top_k"), Some(&Valor::Nulo));
        assert_eq!(r.obtener("rerank"), Some(&Valor::Texto("x".into())));
        assert_eq!(r.obtener("expand_semantic"), Some(&Valor::Booleano(false)));
    }

    #[test]
    fn nivel_desconocido_da_el_mensaje_de_node() {
        let t = presets_predeterminados();
        for (nivel, texto) in [
            (Valor::Texto("x".into()), "x"),
            (Valor::Numero(5.0), "5"),
            (Valor::Booleano(true), "true"),
        ] {
            let e = resolver_esfuerzo(Some(&nivel), &Objeto::new(), &t).unwrap_err();
            assert_eq!(
                e.to_string(),
                format!("effort: valor desconocido «{texto}». Válidos: low | medium | high | max.")
            );
        }
    }
}
