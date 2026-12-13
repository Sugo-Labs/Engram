//! El evento `manual_recall` del canario (`logManualRecall` de Node): la huella de la consulta, los
//! ids devueltos y la tupla (contexto, acción) del bucle adaptativo. Contenido CERO: solo hashes,
//! números e ids locales. El orden de las claves es el de Node (el registro se compara byte a byte).
//!
//! Puerta pública (del módulo): [`Telemetria`], [`evento`].

use super::argumentos::Peticion;
use super::ramas::Coincidencias;
use super::render::Render;
use crate::compat_js::{a_fijo_js, es_verdadero_js};
use crate::formato::spark::Nivel;
use crate::herramientas::EventoCanario;
use crate::hooks::canario::{huella_de_consulta, FUENTE_RECALL_MANUAL};
use crate::json::{Objeto, Valor};

/// `top_k` que el canario anota sin uno fijado: el 15 literal de Node, no el del entorno.
const TOP_K_DEL_CANARIO: f64 = 15.0;

/// Lo que el evento necesita además de la petición y las coincidencias.
pub(super) struct Telemetria<'a> {
    /// El umbral base (`baseThreshold`).
    pub umbral_base: f64,
    /// El render, salvo en el MISS.
    pub render: Option<&'a Render>,
    /// El texto final (con la colmena), para `bytes`.
    pub texto: &'a str,
    /// `hiveMeta`, si salió la pregunta.
    pub colmena: Option<Objeto>,
}

/// `+x.toFixed(4)`: el número redondeado como lo deja JavaScript al releer su texto.
fn fijo4(x: f64) -> Valor {
    Valor::Numero(a_fijo_js(x, 4).parse::<f64>().unwrap_or(f64::NAN))
}

/// El evento de un recall.
pub(super) fn evento(p: &Peticion, c: &Coincidencias, t: Telemetria<'_>) -> EventoCanario {
    let o = &p.opciones;
    let mut carga = Objeto::new();
    let (huella, longitud) = huella_de_consulta(&p.consulta);
    carga.insertar("query_hash", Valor::Texto(huella));
    carga.insertar("query_len", Valor::Numero(longitud as f64));
    carga.insertar("n_matches", Valor::Numero(c.filas.len() as f64));
    carga.insertar(
        "ids",
        Valor::Lista(
            c.filas
                .iter()
                .map(|f| Valor::Numero(f.memoria.id.valor() as f64))
                .collect(),
        ),
    );
    let top_k = Valor::Numero(o.top_k.map_or(TOP_K_DEL_CANARIO, |k| k.get() as f64));
    let umbral = Valor::Numero(o.umbral.unwrap_or(t.umbral_base));
    // `options.adaptive ?? false`: el valor crudo (un `null` cuenta como ausente).
    let adaptativo = match &o.adaptativo {
        None | Some(Valor::Nulo) => Valor::Booleano(false),
        Some(v) => v.clone(),
    };
    let Some(r) = t.render else {
        carga.insertar("effort", p.esfuerzo.clone());
        let mut mandos = Objeto::new();
        mandos.insertar("top_k", top_k);
        mandos.insertar("threshold", umbral);
        mandos.insertar("adaptive", adaptativo);
        carga.insertar("knobs", Valor::Objeto(mandos));
        return cerrar(carga, c, t.colmena, false);
    };
    let cuenta = |n: Nivel| Valor::Numero(r.niveles.iter().filter(|x| **x == n).count() as f64);
    carga.insertar("bytes", Valor::Numero(t.texto.len() as f64));
    carga.insertar("n_full", cuenta(Nivel::Completo));
    carga.insertar("n_index", cuenta(Nivel::Indice));
    carga.insertar("n_stub", cuenta(Nivel::Servido));
    carga.insertar("effort", p.esfuerzo.clone());
    let mut mandos = Objeto::new();
    mandos.insertar("top_k", top_k);
    mandos.insertar("threshold", umbral);
    mandos.insertar("full_limit", Valor::Numero(p.limite_completos));
    mandos.insertar(
        "expand_entities",
        Valor::Booleano(o.expansion.entidades == Some(true)),
    );
    mandos.insertar("adaptive", adaptativo.clone());
    carga.insertar("knobs", Valor::Objeto(mandos));
    let mut sims: Vec<f64> = c.filas.iter().filter_map(|f| f.similitud).collect();
    sims.sort_by(|a, b| b.total_cmp(a));
    let piso = match sims.last() {
        Some(s) if es_verdadero_js(&adaptativo) => fijo4(*s),
        _ => Valor::Nulo,
    };
    carga.insertar("adaptive_floor", piso);
    carga.insertar("adaptive_render", Valor::Booleano(r.banda.is_some()));
    let banda = match r.banda {
        Some(b) => {
            let mut o = Objeto::new();
            o.insertar("delta", Valor::Numero(b.delta));
            o.insertar("floor", b.suelo.map_or(Valor::Nulo, Valor::Numero));
            Valor::Objeto(o)
        }
        None => Valor::Nulo,
    };
    carga.insertar("band", banda);
    carga.insertar("sim_max", sims.first().map_or(Valor::Nulo, |s| fijo4(*s)));
    let hueco = match sims.as_slice() {
        [a, b, ..] => fijo4(a - b),
        _ => Valor::Nulo,
    };
    carga.insertar("sim_gap", hueco);
    carga.insertar(
        "tiers",
        Valor::Lista(
            r.niveles
                .iter()
                .map(|n| Valor::Texto(n.nombre().to_string()))
                .collect(),
        ),
    );
    let (pares, fuera) = r.puentes.unwrap_or((0, 0));
    carga.insertar("n_bridge_pairs", Valor::Numero(pares as f64));
    carga.insertar("n_bridge_out", Valor::Numero(fuera as f64));
    cerrar(carga, c, t.colmena, true)
}

/// Los anexos opcionales del final: `rerank`, `exp` (solo con resultados) y `hive`.
fn cerrar(
    mut carga: Objeto,
    c: &Coincidencias,
    colmena: Option<Objeto>,
    con_experimento: bool,
) -> EventoCanario {
    if let Some(r) = &c.rerank {
        carga.insertar("rerank", Valor::Objeto(r.clone()));
    }
    if let (true, Some(x)) = (con_experimento, &c.experimento) {
        carga.insertar("exp", Valor::Objeto(x.clone()));
    }
    if let Some(h) = colmena {
        carga.insertar("hive", Valor::Objeto(h));
    }
    EventoCanario {
        fuente: FUENTE_RECALL_MANUAL,
        carga,
    }
}
