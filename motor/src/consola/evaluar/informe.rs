//! Presentación del resultado: informe de texto, JSON y la etiqueta de cada modo (porte de
//! `modeTag`, `renderReport` y los volcados `--json` de `bin/eval.js`).
//!
//! Solo formatea: no mide ni decide. Las cifras llegan ya redondeadas por su dueño
//! ([`super::ejecucion`]) y aquí se imprimen tal cual, con la misma aritmética de texto de JS.
//!
//! Puerta pública: [`Contexto`], [`texto_informe`], [`json_resultado`] y [`json_agregado`].

use super::argumentos::Opciones;
use super::ejecucion::{Agregado, Entrada, Medida, Resultado};
use super::metricas::{intervalo_bootstrap, r3};
use super::modos::Modo;
use crate::colores::Paleta;
use crate::compat_js::{a_cadena_js, a_fijo_js, cortar_utf16, rellenar_der_js};
use crate::json::{numero_a_texto, Objeto, Valor};

/// Lo que el informe necesita saber del entorno de la medición además del resultado.
pub struct Contexto<'a> {
    /// Colores de la salida.
    pub paleta: &'a Paleta,
    /// Opciones de la línea de órdenes.
    pub opciones: &'a Opciones,
    /// `lesson_weight` del modo dual (para su etiqueta).
    pub peso_leccion: f64,
    /// Umbral del hook (para la etiqueta del modo `hook`).
    pub umbral_hook: f64,
    /// Componentes eliminadas del blanqueo tal como las dio el entorno (`ENGRAM_WHITEN_K`), vacío
    /// si no hay: solo se rotula, el valor efectivo lo resuelve el recall.
    pub componentes_blanqueo: &'a str,
    /// Nombre del fichero de la base medida; `None` si es el corpus vivo.
    pub corpus: Option<&'a str>,
}

/// Número tal cual lo imprime `${x}` en JS.
fn n(x: f64) -> String {
    numero_a_texto(x)
}

/// Etiqueta de un modo en la cabecera.
fn etiqueta(c: &Contexto<'_>) -> String {
    let p = c.paleta;
    let con = |t: String| format!("{}{t}{}", p.cyan, p.reset);
    match c.opciones.modo {
        Modo::Dual => con(format!("DUAL (lesson_weight={})", n(c.peso_leccion))),
        Modo::Rrf => con("RRF (coseno + BM25/FTS5, fusión por rango k=60)".to_owned()),
        Modo::Banded => {
            con("BANDED (gate similitud Δ0.03 + RRF/BM25 desempata en banda)".to_owned())
        }
        Modo::Whiten => con(format!(
            "WHITEN (all-but-the-top, k={})",
            if c.componentes_blanqueo.is_empty() {
                "2"
            } else {
                c.componentes_blanqueo
            }
        )),
        Modo::Hook => con(format!(
            "HOOK-PARITY (weights+boost, thr={})",
            a_fijo_js(c.umbral_hook, 4)
        )),
        Modo::Pure => "pure (trigger-only, thr=0)".to_owned(),
    }
}

/// La línea «corpus:» (con la base medida o con el aviso de corpus vivo).
pub fn linea_corpus(p: &Paleta, corpus: Option<&str>) -> String {
    let etiqueta = corpus.map_or_else(
        || {
            format!(
                "{}corpus VIVO compartido (drift posible){}",
                p.yellow, p.reset
            )
        },
        |f| format!("fixture ({f})"),
    );
    format!("{}corpus:{} {etiqueta}\n", p.dim, p.reset)
}

/// Id de un caso como lo imprime `${e.id}`.
fn id_de(e: &Entrada) -> String {
    e.caso
        .id
        .as_ref()
        .map_or_else(|| "undefined".to_owned(), a_cadena_js)
}

fn unir(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

/// Cabecera de bloque con la regla de 78 columnas.
fn cabecera(c: &Contexto<'_>, titulo: &str) -> String {
    let p = c.paleta;
    format!(
        "\n{b}{titulo}{r}  {d}k={}, fetch={}{r} · modo: {}\n{}{}\n",
        c.opciones.k,
        c.opciones.candidatos,
        etiqueta(c),
        linea_corpus(p, c.corpus),
        "─".repeat(78),
        b = p.bold,
        d = p.dim,
        r = p.reset
    )
}

/// Bloque `--report`: una línea por consulta, agrupadas por familia de caso.
fn detalle(c: &Contexto<'_>, r: &Resultado) -> String {
    let p = c.paleta;
    let k = c.opciones.k;
    let mut grupos: Vec<(String, Vec<&Entrada>)> = Vec::new();
    for e in &r.entradas {
        let modo = e
            .caso
            .modo
            .as_ref()
            .map_or_else(|| "undefined".to_owned(), a_cadena_js);
        match grupos.iter_mut().find(|(m, _)| *m == modo) {
            Some((_, es)) => es.push(e),
            None => grupos.push((modo, vec![e])),
        }
    }
    let mut t = String::new();
    for (modo, entradas) in grupos {
        t.push_str(&format!("\n{}● modo: {modo}{}\n", p.cyan, p.reset));
        for e in entradas {
            let consulta = cortar_utf16(&e.caso.consulta, 0, 54);
            match &e.medida {
                Medida::Negativa { limpia, violadores } => {
                    t.push_str(&format!(
                        "  {}{} {}{} [neg] top_sim={} {}  {}«{consulta}»{}\n",
                        if *limpia { p.green } else { p.red },
                        if *limpia { "✓" } else { "✗" },
                        id_de(e),
                        p.reset,
                        e.sim_superior.map_or_else(|| "null".to_owned(), n),
                        if *limpia {
                            "limpio".to_owned()
                        } else {
                            format!("VIOLA: {}", unir(violadores))
                        },
                        p.gray,
                        p.reset
                    ));
                }
                Medida::Positiva(m) => {
                    let marca = match (m.encontrada, m.rango_acierto) {
                        (true, Some(1)) => format!("{}✓", p.green),
                        (true, _) => format!("{}~", p.yellow),
                        (false, _) => format!("{}✗", p.red),
                    };
                    let primeros: Vec<i64> = e.ordenados.iter().take(5).copied().collect();
                    t.push_str(&format!(
                        "  {marca} {}{} rank={} P@{k}={} nDCG={} hookOK={}/{} {}rel=[{}] got=[{}]{}\n",
                        id_de(e),
                        p.reset,
                        m.rango_acierto.map_or_else(|| "—".to_owned(), |x| x.to_string()),
                        n(r3(m.precision)),
                        n(r3(m.ndcg)),
                        m.sobreviven_hook,
                        e.caso.relevantes.len(),
                        p.gray,
                        unir(&e.caso.relevantes),
                        unir(&primeros),
                        p.reset
                    ));
                }
            }
        }
    }
    t
}

/// Bloque «Agregado».
fn bloque_agregado(c: &Contexto<'_>, a: &Agregado) -> String {
    let p = c.paleta;
    let k = c.opciones.k;
    let mut filas: Vec<(String, String)> = vec![
        (format!("precision@{k}"), n(a.precision)),
        (format!("recall@{k}"), n(a.recall)),
        ("MRR".to_owned(), n(a.mrr)),
        (format!("nDCG@{k}"), n(a.ndcg)),
        (
            format!(
                "found_rate (algún relevante en top-{})",
                c.opciones.candidatos
            ),
            n(a.found_rate),
        ),
    ];
    if c.opciones.modo == Modo::Hook {
        filas.push((
            "found_rate INYECTADO (tras filtro dinámico)".to_owned(),
            n(a.found_rate_inyectado),
        ));
    }
    filas.push((
        "separabilidad (mediana gap rel−noRel)".to_owned(),
        a.separabilidad.map_or_else(|| "n/a".to_owned(), n),
    ));
    if a.n_serendipia > 0 {
        filas.push((
            format!("serendipia@{k} (found, n={})", a.n_serendipia),
            a.serendipia_found.map_or_else(|| "null".to_owned(), n),
        ));
    }
    filas.push((
        "negativos limpios".to_owned(),
        format!("{}/{}", a.negativos_limpios, a.negativos_total),
    ));
    let mut t = format!("\n{}Agregado{}\n", p.bold, p.reset);
    for (etiqueta, valor) in filas {
        t.push_str(&format!(
            "  {} {}{valor}{}\n",
            rellenar_der_js(&etiqueta, 42),
            p.bold,
            p.reset
        ));
    }
    t.push_str(&format!(
        "  {}casos: {} ({} positivos, {} negativos){}\n",
        p.dim, a.n_casos, a.n_positivos, a.n_negativos, p.reset
    ));
    if a.por_categoria.len() > 1 {
        t.push_str(&format!("\n{}Por categoría{}\n", p.bold, p.reset));
        for cat in &a.por_categoria {
            t.push_str(&format!(
                "  {} n={} found={} MRR={} recall@{k}={}\n",
                rellenar_der_js(&cat.nombre, 12),
                rellenar_der_js(&cat.n.to_string(), 3),
                rellenar_der_js(&n(cat.found_rate), 6),
                rellenar_der_js(&n(cat.mrr), 6),
                n(cat.recall)
            ));
        }
        if let Some(nc) = &a.techo_ruido {
            t.push_str(&format!(
                "  {} n={} {}techo de ruido: top_sim mediana={} · máx={}{}\n",
                rellenar_der_js("noise-floor", 12),
                rellenar_der_js(&nc.n.to_string(), 3),
                p.dim,
                nc.mediana.map_or_else(|| "null".to_owned(), n),
                n(nc.maximo),
                p.reset
            ));
        }
    }
    t
}

/// Bloque `--ci`: intervalos de confianza por bootstrap (con n pequeño exponen si una diferencia
/// entre variantes es señal o ruido).
fn bloque_ci(c: &Contexto<'_>, r: &Resultado, b: usize) -> String {
    let p = c.paleta;
    let k = c.opciones.k;
    let intervalo = |ci: Option<(f64, f64)>| {
        ci.map_or_else(
            || "n/a".to_owned(),
            |(lo, hi)| format!("[{}, {}]", n(lo), n(hi)),
        )
    };
    let pos: Vec<_> = r.positivas().collect();
    let filas = [
        (
            "found_rate".to_owned(),
            intervalo_bootstrap(
                pos.iter()
                    .map(|(_, m)| Some(f64::from(u8::from(m.encontrada)))),
                b,
            ),
        ),
        (
            "MRR".to_owned(),
            intervalo_bootstrap(pos.iter().map(|(_, m)| Some(m.rr)), b),
        ),
        (
            format!("nDCG@{k}"),
            intervalo_bootstrap(pos.iter().map(|(_, m)| Some(m.ndcg)), b),
        ),
        (
            "separabilidad".to_owned(),
            intervalo_bootstrap(pos.iter().map(|(_, m)| m.brecha), b),
        ),
    ];
    let mut t = format!(
        "\n{}IC bootstrap 95%{} {}(B={b}, n={} positivos){}\n",
        p.bold,
        p.reset,
        p.dim,
        pos.len(),
        p.reset
    );
    for (etiqueta, ci) in filas {
        t.push_str(&format!(
            "  {} {}{}{}\n",
            rellenar_der_js(&etiqueta, 42),
            p.bold,
            intervalo(ci),
            p.reset
        ));
    }
    if r.agregado.por_categoria.len() > 1 {
        t.push_str(&format!(
            "\n{}IC 95% found_rate por categoría{} {}(objetivo ancho <0.15){}\n",
            p.bold, p.reset, p.dim, p.reset
        ));
        for cat in &r.agregado.por_categoria {
            let de_la_categoria: Vec<_> = pos
                .iter()
                .filter(|(e, _)| e.caso.categoria.as_deref().unwrap_or("single") == cat.nombre)
                .collect();
            let ci = intervalo_bootstrap(
                de_la_categoria
                    .iter()
                    .map(|(_, m)| Some(f64::from(u8::from(m.encontrada)))),
                b,
            );
            let ancho = ci.map(|(lo, hi)| r3(hi - lo));
            let bien = ancho.is_some_and(|a| a < 0.15);
            t.push_str(&format!(
                "  {} {} ancho={} {}{}\n",
                rellenar_der_js(&cat.nombre, 12),
                intervalo(ci),
                ancho.map_or_else(|| "n/a".to_owned(), n),
                if bien {
                    format!("{}✓", p.green)
                } else {
                    format!("{}(provisional, n={})", p.yellow, cat.n)
                },
                p.reset
            ));
        }
    }
    t
}

/// El informe completo de texto de una medición.
pub fn texto_informe(c: &Contexto<'_>, r: &Resultado) -> String {
    let titulo = format!(
        "SUGO Engram · eval del retrieval (golden {}, n={})",
        c.opciones.banco.nombre(),
        r.agregado.n_casos
    );
    let mut t = cabecera(c, &titulo);
    if c.opciones.informe {
        t.push_str(&detalle(c, r));
    }
    t.push_str(&bloque_agregado(c, &r.agregado));
    if let Some(b) = c.opciones.ci {
        t.push_str(&bloque_ci(c, r, b));
    }
    t
}

fn num(x: f64) -> Valor {
    Valor::Numero(x)
}

fn opcional_num(x: Option<f64>) -> Valor {
    x.map_or(Valor::Nulo, Valor::Numero)
}

fn lista_ids(ids: &[i64]) -> Valor {
    Valor::Lista(ids.iter().map(|i| num(*i as f64)).collect())
}

/// Los agregados con la forma que Node congela y vuelca (mismas claves, mismo orden).
pub fn json_agregado(a: &Agregado) -> Valor {
    let mut o = Objeto::new();
    o.insertar("mode", Valor::Texto(a.modo.nombre().to_owned()));
    o.insertar("k", num(a.k as f64));
    o.insertar("n_cases", num(a.n_casos as f64));
    o.insertar("n_positive", num(a.n_positivos as f64));
    o.insertar("n_negative", num(a.n_negativos as f64));
    o.insertar("precision_at_k", num(a.precision));
    o.insertar("recall_at_k", num(a.recall));
    o.insertar("mrr", num(a.mrr));
    o.insertar("ndcg_at_k", num(a.ndcg));
    o.insertar("found_rate", num(a.found_rate));
    o.insertar("found_rate_injected", num(a.found_rate_inyectado));
    o.insertar("negatives_clean", num(a.negativos_limpios as f64));
    o.insertar("negatives_total", num(a.negativos_total as f64));
    o.insertar("separability_median", opcional_num(a.separabilidad));
    o.insertar("n_serendipity", num(a.n_serendipia as f64));
    o.insertar("serendipity_found_rate", opcional_num(a.serendipia_found));
    let mut cats = Objeto::new();
    for c in &a.por_categoria {
        let mut m = Objeto::new();
        m.insertar("n", num(c.n as f64));
        m.insertar("found_rate", num(c.found_rate));
        m.insertar("mrr", num(c.mrr));
        m.insertar("recall_at_k", num(c.recall));
        cats.insertar(c.nombre.as_str(), Valor::Objeto(m));
    }
    o.insertar("by_category", Valor::Objeto(cats));
    if let Some(t) = &a.techo_ruido {
        let mut m = Objeto::new();
        m.insertar("n", num(t.n as f64));
        m.insertar("median_top_sim", opcional_num(t.mediana));
        m.insertar("max_top_sim", num(t.maximo));
        o.insertar("noise_ceiling", Valor::Objeto(m));
    }
    Valor::Objeto(o)
}

/// Una consulta con la forma `per_query` de Node.
fn json_entrada(e: &Entrada) -> Valor {
    let mut o = Objeto::new();
    // `id` y `mode` indefinidos no se serializan (`JSON.stringify` omite `undefined`).
    if let Some(id) = &e.caso.id {
        o.insertar("id", id.clone());
    }
    if let Some(m) = &e.caso.modo {
        o.insertar("mode", m.clone());
    }
    o.insertar("query", Valor::Texto(e.caso.consulta.clone()));
    o.insertar(
        "category",
        e.caso.categoria.clone().map_or(Valor::Nulo, Valor::Texto),
    );
    o.insertar("relevant", lista_ids(&e.caso.relevantes));
    o.insertar("forbidden", lista_ids(&e.caso.prohibidos));
    o.insertar("ranked", lista_ids(&e.ordenados));
    o.insertar("top_sim", opcional_num(e.sim_superior));
    match &e.medida {
        Medida::Negativa { limpia, violadores } => {
            o.insertar("negative_clean", Valor::Booleano(*limpia));
            o.insertar("violators", lista_ids(violadores));
        }
        Medida::Positiva(m) => {
            o.insertar("precision", num(m.precision));
            o.insertar("recall", num(m.recall));
            o.insertar("mrr", num(m.rr));
            o.insertar("ndcg", num(m.ndcg));
            o.insertar(
                "first_hit_rank",
                opcional_num(m.rango_acierto.map(|x| x as f64)),
            );
            o.insertar("found", Valor::Booleano(m.encontrada));
            o.insertar("hook_survivors", num(m.sobreviven_hook as f64));
            o.insertar("injected_found", Valor::Booleano(m.inyectada));
            o.insertar("sep_gap", opcional_num(m.brecha));
        }
    }
    Valor::Objeto(o)
}

/// El volcado `--json`: `{aggregate, per_query}`.
pub fn json_resultado(r: &Resultado) -> Valor {
    let mut o = Objeto::new();
    o.insertar("aggregate", json_agregado(&r.agregado));
    o.insertar(
        "per_query",
        Valor::Lista(r.entradas.iter().map(json_entrada).collect()),
    );
    Valor::Objeto(o)
}
