//! Barrido del piso adaptativo (`--adaptive-sweep`, porte de `runAdaptiveSweep` y `renderSweep` de
//! `bin/eval.js`): compara N arranques estrictos contra el brazo sin piso adaptativo.
//!
//! Emula la HERRAMIENTA MCP `recall` (no los modos de ranking del gate): `top_k` 15 y piso absoluto
//! 0,55 son los valores por defecto de la herramienta. Mide lo que importa para decidir: cuánto se
//! ahorra (Sparks devueltos, proxy de tokens) y cuánto cuesta (found, MRR, serendipia, multi-hop).
//! Es un experimento: no congela línea base y toda cifra con n pequeño es provisional.
//!
//! Puerta pública: [`barrer`], [`Resumen`], [`texto_barrido`] y [`json_barrido`].

use std::collections::HashSet;

use super::argumentos::{Barrido, Opciones};
use super::banco::Caso;
use super::ejecucion::{opciones_del_caso, Medicion};
use super::informe::linea_corpus;
use super::metricas::{media, r3, rango_reciproco, recall_en_k};
use super::modos::{opciones_de_recall, ConfigHook};
use crate::colores::Paleta;
use crate::compat_js::rellenar_der_js;
use crate::json::{numero_a_texto, objeto, Objeto, Valor};

/// `top_k` por defecto de la herramienta `recall`.
const TOP_K_HERRAMIENTA: f64 = 15.0;
/// Piso absoluto (umbral) por defecto de la herramienta.
const PISO_HERRAMIENTA: f64 = 0.55;

/// Resumen de un brazo del barrido.
#[derive(Debug, Clone, PartialEq)]
pub struct Resumen {
    /// `OFF` o `≥<arranque>`.
    pub etiqueta: String,
    /// Sparks devueltos de media en las consultas positivas.
    pub devueltos_pos: f64,
    /// Sparks devueltos de media en las de ruido.
    pub devueltos_neg: f64,
    /// Fracción con algún relevante devuelto.
    pub found_rate: f64,
    /// Rango recíproco medio.
    pub mrr: f64,
    /// Recall@k medio.
    pub recall: f64,
    /// Fracción de serendipia encontrada.
    pub serendipia: f64,
    /// Recall@k medio de las multi-hop.
    pub multihop: f64,
    /// `limpias/total` de las negativas.
    pub limpios: String,
}

/// Lo medido de una consulta en un brazo.
struct Medida {
    categoria: String,
    devueltos: usize,
    negativa: bool,
    limpia: bool,
    rr: f64,
    encontrada: bool,
    recall: f64,
}

/// Valor de una celda por si es 0/1.
fn uno(b: bool) -> Option<f64> {
    Some(f64::from(u8::from(b)))
}

fn resumir(etiqueta: String, medidas: &[Medida]) -> Resumen {
    let pos: Vec<&Medida> = medidas.iter().filter(|m| !m.negativa).collect();
    let neg: Vec<&Medida> = medidas.iter().filter(|m| m.negativa).collect();
    let de = |c: &str| {
        pos.iter()
            .filter(|m| m.categoria == c)
            .copied()
            .collect::<Vec<_>>()
    };
    Resumen {
        etiqueta,
        devueltos_pos: r3(media(pos.iter().map(|m| Some(m.devueltos as f64)))),
        devueltos_neg: r3(media(neg.iter().map(|m| Some(m.devueltos as f64)))),
        found_rate: r3(media(pos.iter().map(|m| uno(m.encontrada)))),
        mrr: r3(media(pos.iter().map(|m| Some(m.rr)))),
        recall: r3(media(pos.iter().map(|m| Some(m.recall)))),
        serendipia: r3(media(de("serendipia").iter().map(|m| uno(m.encontrada)))),
        multihop: r3(media(de("multi-hop").iter().map(|m| Some(m.recall)))),
        limpios: format!("{}/{}", neg.iter().filter(|m| m.limpia).count(), neg.len()),
    }
}

/// Barre los brazos sobre `casos`. Cada consulta se embebe UNA vez y se comparte entre brazos.
///
/// # Errors
/// El mensaje de un fallo del embebedor o del recall.
pub fn barrer(
    m: &mut Medicion<'_>,
    casos: &[Caso],
    hook: &ConfigHook,
    o: &Opciones,
    barrido: &Barrido,
    peso_leccion: f64,
) -> Result<Vec<Resumen>, String> {
    let mut brazos: Vec<(String, Option<f64>)> = vec![("OFF".to_owned(), None)];
    brazos.extend(
        barrido
            .estrictos
            .iter()
            .map(|v| (format!("≥{}", numero_a_texto(*v)), Some(*v))),
    );
    let mut medidas: Vec<Vec<Medida>> = brazos.iter().map(|_| Vec::new()).collect();
    for caso in casos {
        let vector = m.vector(caso)?;
        let relevantes: HashSet<i64> = caso.relevantes.iter().copied().collect();
        let prohibidos: HashSet<i64> = caso.prohibidos.iter().copied().collect();
        for (i, (_, estricto)) in brazos.iter().enumerate() {
            let mut opciones = opciones_de_recall(
                o.modo,
                &caso.consulta,
                hook,
                &[],
                o.candidatos,
                peso_leccion,
            );
            opciones.insertar("top_k", Valor::Numero(TOP_K_HERRAMIENTA));
            opciones.insertar("threshold", Valor::Numero(PISO_HERRAMIENTA));
            if let Some(v) = estricto {
                let mut adaptativo = Objeto::new();
                adaptativo.insertar("strict", Valor::Numero(*v));
                adaptativo.insertar("target_n", Valor::Numero(barrido.objetivo as f64));
                opciones.insertar("adaptive", Valor::Objeto(adaptativo));
            }
            let filas = m.recuperar(caso, &vector, &opciones_del_caso(caso, opciones))?;
            let ordenados: Vec<i64> = filas.iter().map(|f| f.memoria.id.valor()).collect();
            let negativa = relevantes.is_empty();
            let rr = rango_reciproco(&ordenados, &relevantes);
            medidas[i].push(Medida {
                categoria: caso
                    .categoria
                    .clone()
                    .unwrap_or_else(|| "single".to_owned()),
                devueltos: filas.len(),
                negativa,
                limpia: negativa
                    && ordenados
                        .iter()
                        .take(o.k)
                        .all(|id| !prohibidos.contains(id)),
                rr,
                encontrada: rr > 0.0,
                recall: recall_en_k(&ordenados, &relevantes, o.k).unwrap_or(0.0),
            });
        }
    }
    Ok(brazos
        .into_iter()
        .zip(medidas)
        .map(|((etiqueta, _), m)| resumir(etiqueta, &m))
        .collect())
}

/// Volcado `--adaptive-sweep --json`.
pub fn json_barrido(resumen: &[Resumen], objetivo: usize) -> Valor {
    let filas = resumen
        .iter()
        .map(|r| {
            objeto([
                ("label", Valor::Texto(r.etiqueta.clone())),
                ("returned_pos", Valor::Numero(r.devueltos_pos)),
                ("returned_neg", Valor::Numero(r.devueltos_neg)),
                ("found_rate", Valor::Numero(r.found_rate)),
                ("mrr", Valor::Numero(r.mrr)),
                ("recall_at_k", Valor::Numero(r.recall)),
                ("serendipity_found", Valor::Numero(r.serendipia)),
                ("multihop_recall", Valor::Numero(r.multihop)),
                ("negatives_clean", Valor::Texto(r.limpios.clone())),
            ])
        })
        .collect();
    objeto([
        ("target_n", Valor::Numero(objetivo as f64)),
        ("summary", Valor::Lista(filas)),
    ])
}

/// Informe de texto del barrido.
pub fn texto_barrido(
    p: &Paleta,
    o: &Opciones,
    objetivo: usize,
    corpus: Option<&str>,
    resumen: &[Resumen],
) -> String {
    let k = o.k;
    let mut t = format!(
        "\n{}SUGO Engram · barrido del piso adaptativo (#495) — golden {}{}\n",
        p.bold,
        o.banco.nombre(),
        p.reset
    );
    t.push_str(&format!(
        "{}emula la tool MCP: top_k={}, piso absoluto={}, target_n={objetivo}, k={k} · modo base: {}{}\n",
        p.dim,
        numero_a_texto(TOP_K_HERRAMIENTA),
        numero_a_texto(PISO_HERRAMIENTA),
        o.modo.nombre(),
        p.reset
    ));
    t.push_str(&linea_corpus(p, corpus));
    t.push_str(&"─".repeat(96));
    t.push('\n');
    let cabecera = [
        ("brazo", 8),
        ("dev.pos", 8),
        ("dev.noise", 10),
        ("found", 7),
        ("MRR", 7),
        (&*format!("recall@{k}"), 9),
        ("serendipia", 11),
        ("multi-hop", 10),
        ("neg.limpios", 11),
    ];
    t.push_str("  ");
    for (h, w) in cabecera {
        t.push_str(&rellenar_der_js(h, w));
    }
    t.push('\n');
    let apagado = resumen.first();
    for fila in resumen {
        let celdas = [
            (fila.etiqueta.clone(), 8),
            (numero_a_texto(fila.devueltos_pos), 8),
            (numero_a_texto(fila.devueltos_neg), 10),
            (numero_a_texto(fila.found_rate), 7),
            (numero_a_texto(fila.mrr), 7),
            (numero_a_texto(fila.recall), 9),
            (numero_a_texto(fila.serendipia), 11),
            (numero_a_texto(fila.multihop), 10),
            (fila.limpios.clone(), 11),
        ];
        let linea: String = celdas.iter().map(|(c, w)| rellenar_der_js(c, *w)).collect();
        // Señal rápida frente a OFF: pérdida de found o de serendipia en amarillo.
        let perdida = apagado.is_some_and(|off| {
            !std::ptr::eq(off, fila)
                && (fila.found_rate < off.found_rate || fila.serendipia < off.serendipia)
        });
        t.push_str(&format!(
            "  {}{linea}{}\n",
            if perdida { p.yellow } else { "" },
            p.reset
        ));
    }
    t.push_str(&format!(
        "\n{}dev.pos/dev.noise = Sparks devueltos de media (proxy de tokens) en consultas positivas / de ruido.\nExperimento sin gate de baseline: toda cifra es provisional con n pequeño — decide con IC en mano (--ci del eval normal).{}\n",
        p.dim, p.reset
    ));
    t
}
