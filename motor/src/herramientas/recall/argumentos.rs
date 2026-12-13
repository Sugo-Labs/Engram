//! Los argumentos de `recall` convertidos en una [`Peticion`]: el dial `effort`, la consulta, el
//! objeto `options` que Node le pasaba al motor y los mandos que solo mira el handler (cupo de
//! completos, `no_dedup`, `rerank`).
//!
//! Por qué el objeto `options` de Node se construye tal cual (y no directamente las
//! [`OpcionesRecall`]): un experimento activo mezcla sus brazos encima (`{...options, ...arm}`) y el
//! canario registra `options` con sus `??`; la traducción a opciones del motor tiene UN dueño
//! ([`OpcionesRecall::desde_js`]) y se aplica a cada objeto resultante.
//!
//! Tipos ajenos al esquema (DH-1 ampliada, ver `MIGRACION.md`): `top_k`, `threshold`,
//! `created_after` y `created_before` que no son número, o `sector` y `topic` que no son texto (un
//! `null` cuenta como ausente) se rechazan antes de embeber. Node los coaccionaba (un `top_k` de
//! texto, un filtro de fecha de texto que SQLite compara como texto, un número como filtro de
//! texto). `order_by` NO entra: Node lo pasaba a texto y lo rechazaba con su mensaje, y eso se
//! replica tal cual ([`OpcionesRecall::desde_js`] lo convierte igual).
//!
//! Puerta pública (del módulo): [`Peticion`], [`leer`].

use super::entorno::EntornoDelRecall;
use crate::herramientas::argumentos::{debe_ser_numero, debe_ser_texto};
use crate::json::{Objeto, Valor};
use crate::recall::{
    esfuerzo_admite_corte_relativo, resolver_esfuerzo, OpcionesRecall, DELTA_TOPIC_PREDETERMINADO,
};

/// Claves que Node copia a `options` si no son `undefined` (un `null` viaja).
const COPIADAS: [&str; 9] = [
    "top_k",
    "threshold",
    "adaptive",
    "sector",
    "topic",
    "include_superseded",
    "order_by",
    "created_after",
    "created_before",
];
const NUMERICAS: [&str; 4] = ["top_k", "threshold", "created_after", "created_before"];
const TEXTUALES: [&str; 2] = ["sector", "topic"];

/// Una llamada a `recall` ya leída.
#[derive(Debug, Clone)]
pub(super) struct Peticion {
    /// La consulta (texto no vacío).
    pub consulta: String,
    /// El `options` de Node.
    pub opciones_js: Objeto,
    /// Lo mismo traducido para el motor.
    pub opciones: OpcionesRecall,
    /// `args.effort ?? null`, crudo, para el canario.
    pub esfuerzo: Valor,
    /// `fullLimit`: el `full_limit` resuelto si es entero no negativo; si no, el del entorno.
    pub limite_completos: f64,
    /// `full_limit` puesto por el LLAMANTE (no por preset ni entorno): manda por posición y como
    /// cuota, como siempre. Sin él, con el reordenador puntuando, el límite es solo un techo.
    pub limite_explicito: bool,
    /// `no_dedup === true`.
    pub sin_dedup: bool,
    /// `rerank` si es booleano: cualquier otro valor cuenta como ausente en la compuerta de Node.
    pub rerank: Option<bool>,
}

/// Lee los argumentos (`args ?? {}`; uno que no es objeto se lee como vacío: en Node sus campos son
/// `undefined`).
///
/// # Errors
/// El mensaje SIN el prefijo `recall: `: el del `effort` desconocido o la opción adaptativa mal
/// formada, el de la consulta que falta y los de DH-1.
pub(super) fn leer(args: &Valor, e: &EntornoDelRecall) -> Result<Peticion, String> {
    let vacio = Objeto::new();
    let crudos = args.como_objeto().unwrap_or(&vacio);
    let r = resolver_esfuerzo(crudos.obtener("effort"), crudos, &e.presets)
        .map_err(|e| e.to_string())?;
    let consulta = match r.obtener("query") {
        Some(Valor::Texto(q)) if !q.is_empty() => q.clone(),
        _ => return Err("el parámetro `query` es obligatorio (string).".to_string()),
    };
    for clave in NUMERICAS {
        if !matches!(
            r.obtener(clave),
            None | Some(Valor::Nulo | Valor::Numero(_))
        ) {
            return Err(debe_ser_numero(clave));
        }
    }
    for clave in TEXTUALES {
        if !matches!(r.obtener(clave), None | Some(Valor::Nulo | Valor::Texto(_))) {
            return Err(debe_ser_texto(clave));
        }
    }
    let mut opciones_js = opciones_de_node(&r);
    // El corte relativo es el compañero del suelo orgánico: solo rige si el llamante NO fijó su
    // propio `threshold` (un suelo explícito manda entero, como hoy). Se mira en los argumentos
    // CRUDOS porque el preset de `effort` inyecta un `threshold` que no es del llamante. Se mete en
    // `opciones_js` (y no en la estructura ya traducida) para que los brazos del experimento y el
    // reranker, que reconstruyen las opciones desde ahí, lo hereden.
    let suelo_del_llamante = crudos.obtener("threshold").and_then(Valor::como_numero);
    let admite_corte = esfuerzo_admite_corte_relativo(crudos.obtener("effort"));
    if let (None, true, Some(corte)) = (suelo_del_llamante, admite_corte, e.corte_relativo) {
        opciones_js.insertar("relative_cut", Valor::Numero(corte));
    }
    let entero_valido = |v: Option<&Valor>| match v.and_then(Valor::como_numero) {
        Some(n) if n.fract() == 0.0 && n.is_finite() && n >= 0.0 => Some(n),
        _ => None,
    };
    let limite_completos = entero_valido(r.obtener("full_limit")).unwrap_or(e.limite_completos);
    // En los argumentos CRUDOS: `r` mezcla el preset, que no es del llamante.
    let limite_explicito = entero_valido(crudos.obtener("full_limit")).is_some();
    Ok(Peticion {
        consulta,
        opciones: OpcionesRecall::desde_js(&opciones_js),
        opciones_js,
        esfuerzo: crudos.obtener("effort").cloned().unwrap_or(Valor::Nulo),
        limite_completos,
        limite_explicito,
        sin_dedup: r.obtener("no_dedup") == Some(&Valor::Booleano(true)),
        rerank: r.obtener("rerank").and_then(Valor::como_booleano),
    })
}

/// El `options` que el handler de Node construía con los argumentos resueltos.
fn opciones_de_node(r: &Objeto) -> Objeto {
    let mut o = Objeto::new();
    for clave in COPIADAS {
        if let Some(v) = r.obtener(clave) {
            o.insertar(clave, v.clone());
        }
    }
    if let Some(Valor::Lista(temas)) = r.obtener("boost_topics") {
        if !temas.is_empty() {
            let delta = r
                .obtener("boost_delta")
                .and_then(Valor::como_numero)
                .unwrap_or(DELTA_TOPIC_PREDETERMINADO);
            let mut refuerzo = Objeto::new();
            refuerzo.insertar("topics", Valor::Lista(temas.clone()));
            refuerzo.insertar("delta", Valor::Numero(delta));
            o.insertar("topic_boost", Valor::Objeto(refuerzo));
        }
    }
    if r.obtener("expand_entities") == Some(&Valor::Booleano(true)) {
        o.insertar("expand_entities", Valor::Booleano(true));
    }
    // A diferencia de `expand_entities`, el tri-estado entero: un `false` (del agente o del
    // preset `low`) debe llegar al motor para apagar el valor por defecto del entorno.
    if let Some(v) = r.obtener("expand_semantic") {
        o.insertar("expand_semantic", v.clone());
    }
    o
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::config::Config;
    use crate::json::leer as json;
    use crate::recall::CORTE_RELATIVO;

    fn entorno() -> EntornoDelRecall {
        EntornoDelRecall::nuevo(&Config::desde_pares::<_, &str, &str>([]), None)
    }

    /// Entorno con umbrales orgánicos derivados de anclajes cortos (corte relativo encendido).
    fn entorno_con_cortos() -> EntornoDelRecall {
        let r = |p50: f64| crate::recall::Resumen {
            media: p50,
            p10: p50,
            p50,
            p90: p50 + 0.1,
            p95: p50 + 0.15,
            p99: p50 + 0.2,
        };
        let cortos = crate::recall::AnclajesCortos {
            a1c: r(0.3),
            a2c: r(0.5),
        };
        let u = crate::recall::derivar_umbrales(&r(0.4), &r(0.6), None, Some(&cortos));
        EntornoDelRecall::nuevo(&Config::desde_pares::<_, &str, &str>([]), Some(&u))
    }

    fn corte(t: &str) -> Option<f64> {
        let p = leer(&json(t).unwrap(), &entorno_con_cortos()).unwrap();
        p.opciones_js
            .obtener("relative_cut")
            .and_then(Valor::como_numero)
    }

    #[test]
    fn el_corte_relativo_solo_rige_sin_suelo_del_llamante_y_fuera_de_max() {
        // Sin `threshold` propio rige, con o sin `effort` (el preset inyecta su suelo, no el del
        // llamante), y llega traducido al motor.
        assert_eq!(corte(r#"{"query":"q"}"#), Some(CORTE_RELATIVO));
        assert_eq!(
            corte(r#"{"query":"q","effort":"low"}"#),
            Some(CORTE_RELATIVO)
        );
        assert_eq!(
            corte(r#"{"query":"q","effort":"high"}"#),
            Some(CORTE_RELATIVO)
        );
        let p = leer(&json(r#"{"query":"q"}"#).unwrap(), &entorno_con_cortos()).unwrap();
        assert_eq!(p.opciones.corte_relativo, Some(CORTE_RELATIVO));
        // Un `threshold` explícito manda entero (también `0`), y `null` cuenta como ausente.
        assert_eq!(corte(r#"{"query":"q","threshold":0.3}"#), None);
        assert_eq!(corte(r#"{"query":"q","threshold":0,"effort":"low"}"#), None);
        assert_eq!(
            corte(r#"{"query":"q","threshold":null}"#),
            Some(CORTE_RELATIVO)
        );
        // `max` es la inmersión: no recorta.
        assert_eq!(corte(r#"{"query":"q","effort":"max"}"#), None);
        // Sin anclajes cortos (entorno sin orgánicos) no hay corte nunca.
        let p = peticion(r#"{"query":"q"}"#).unwrap();
        assert!(p.opciones_js.obtener("relative_cut").is_none());
    }

    fn peticion(t: &str) -> Result<Peticion, String> {
        leer(&json(t).unwrap(), &entorno())
    }

    #[test]
    fn consulta_obligatoria_y_effort_primero() {
        let falta = "el parámetro `query` es obligatorio (string).";
        assert_eq!(peticion("{}").unwrap_err(), falta);
        assert_eq!(peticion(r#"{"query":""}"#).unwrap_err(), falta);
        assert_eq!(peticion(r#"{"query":3}"#).unwrap_err(), falta);
        assert_eq!(peticion("[1]").unwrap_err(), falta);
        assert!(peticion(r#"{"effort":"x"}"#)
            .unwrap_err()
            .starts_with("effort: valor desconocido"));
    }

    #[test]
    fn tipos_ajenos_son_dh1() {
        assert_eq!(
            peticion(r#"{"query":"q","top_k":"5"}"#).unwrap_err(),
            debe_ser_numero("top_k")
        );
        assert_eq!(
            peticion(r#"{"query":"q","sector":1}"#).unwrap_err(),
            debe_ser_texto("sector")
        );
        assert!(peticion(r#"{"query":"q","order_by":1}"#).is_ok());
        assert!(peticion(r#"{"query":"q","topic":null,"threshold":null}"#).is_ok());
    }

    #[test]
    fn opciones_y_mandos_como_node() {
        let p = peticion(
            r#"{"query":"q","effort":"low","boost_topics":["a"],"expand_entities":"si","no_dedup":true,"rerank":"true"}"#,
        )
        .unwrap();
        let o = &p.opciones_js;
        assert_eq!(o.obtener("expand_semantic"), Some(&Valor::Booleano(false)));
        assert!(o.obtener("expand_entities").is_none());
        assert_eq!(
            o.obtener("topic_boost").and_then(|t| t.campo("delta")),
            Some(&Valor::Numero(0.04))
        );
        assert_eq!(p.limite_completos, 2.0, "full_limit del preset low");
        assert!(!p.limite_explicito, "el del preset no es del llamante");
        assert!(p.sin_dedup);
        // El knob explícito pisa al preset aunque no sea booleano (`resolveEffort` solo rellena
        // los `undefined`), y un `"true"` no abre ni cierra la compuerta: decide el entorno.
        assert_eq!(p.rerank, None, "el rerank explícito pisa el del preset low");
        let p = peticion(r#"{"query":"q","effort":"low"}"#).unwrap();
        assert_eq!(p.rerank, Some(false), "el preset low apaga el reranker");
        assert_eq!(p.esfuerzo, Valor::Texto("low".into()));
        let p = peticion(r#"{"query":"q","full_limit":2.5,"rerank":"true"}"#).unwrap();
        assert_eq!(p.limite_completos, 5.0);
        assert!(!p.limite_explicito, "un 2.5 no es un full_limit válido");
        assert_eq!(p.rerank, None);
        let p = peticion(r#"{"query":"q","effort":"low","full_limit":3}"#).unwrap();
        assert_eq!((p.limite_completos, p.limite_explicito), (3.0, true));
        let p = peticion(r#"{"query":"q","full_limit":0}"#).unwrap();
        assert_eq!((p.limite_completos, p.limite_explicito), (0.0, true));
    }
}
