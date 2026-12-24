//! `engram buscar [-k N] [-t X] [--sector S] [--topic T] [--json] [--db ruta] <consulta...>`:
//! recall desde la terminal (porte de `bin/search.js`). Embebe la consulta con el modelo cargado en
//! ESTE proceso y devuelve los Sparks por similitud coseno.
//!
//! Cáscara fina: el recall es de [`crate::recall::recuperar`] (el mismo `Retrieval.recall` que usa
//! el demonio), el embebedor llega por el [`Entorno`] y el almacén por su puerta. Como en Node
//! (`search.js` llama a `Retrieval.recall` con su refresco por defecto), una búsqueda CUENTA como
//! exposición: sube `recall_count` y fija `last_recalled_at` de lo que imprime, que es todo lo que
//! devuelve el motor (`recall::refrescar_servidas`). Por eso la base se
//! abre en modo mantenimiento, como el resto de órdenes que escriben.
//!
//! No usa el reranker: `search.js` tampoco (es la vista del ranking denso, para depurar el recall).
//!
//! Códigos de salida: 0 hecho (también corpus vacío), 1 falló la búsqueda, 2 error de uso (también
//! la consulta que falta, que en Node es 1), 3 la base no existe.
//!
//! Puerta pública: [`ejecutar`] y [`ejecutar_proceso`].

use crate::saneado::{para_terminal, para_terminal_multilinea};
use std::io::Write;
use std::num::NonZeroUsize;
use std::path::PathBuf;

use crate::almacen::consola::{abrir_en, con_entorno_de_proceso, resolver_ruta, Entorno};
use crate::almacen::estadisticas::estadisticas;
use crate::almacen::ModoAlmacen;
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::colores::Paleta;
use crate::compat_js::{a_fijo_js, analizar_entero_js, analizar_flotante_js, iso_desde_ms};
use crate::json::{escribir, escribir_sangrado, numero_a_texto, objeto, Objeto, Valor};
use crate::recall::expansion::resolver_expansion;
use crate::recall::{recuperar, refrescar_servidas, EntornoRecall, FilaRecall, OpcionesRecall};

/// `top_k` si no se pide otro (el de `search.js`).
const TOP_K_POR_DEFECTO: f64 = 15.0;
/// Umbral si no se pide otro (el de `search.js`; no es el orgánico: la orden fija el suyo).
const UMBRAL_POR_DEFECTO: f64 = 0.55;
/// Anchura de las reglas del texto humano.
const ANCHO: usize = 75;

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "buscar",
    "búsqueda asociativa por similitud coseno (recall desde la terminal)",
)
.con_opciones(&[
    Opcion::valor("max", "N", "Máximo de resultados (por defecto 15).").corto('k'),
    Opcion::valor("umbral", "X", "Similitud mínima 0..1 (por defecto 0.55).").corto('t'),
    Opcion::valor("sector", "X", "Filtra por sector exacto."),
    Opcion::valor("topic", "X", "Filtra por topic exacto."),
    Opcion::DB,
    Opcion::JSON,
])
.con_posicionales(
    "consulta",
    1,
    None,
    "Texto a buscar (varias palabras se unen con espacios).",
)
.con_pie(
    "Ejemplos:
  engram buscar \"tabla HTML en descripción corta\"
  engram buscar \"FPM 502\" -k 5 -t 0.4
  engram buscar \"RRF\" --sector wp-core
  engram buscar \"consulta\" --json | jq '.[].trigger'",
);

/// Argumentos ya analizados.
struct Argumentos {
    consulta: String,
    max: Option<String>,
    umbral: Option<String>,
    sector: Option<String>,
    topic: Option<String>,
    json: bool,
    db: Option<PathBuf>,
}

fn argumentos(l: &Leidos) -> Argumentos {
    let texto = |o: &str| l.valor(o).map(str::to_owned);
    Argumentos {
        consulta: l.posicionales().join(" "),
        max: texto("max"),
        umbral: texto("umbral"),
        sector: texto("sector"),
        topic: texto("topic"),
        json: l.hay("json"),
        db: l.valor("db").map(PathBuf::from),
    }
}

/// `m.sector · m.topic · m.project_scope`, los que existan y no estén vacíos.
fn meta(f: &FilaRecall) -> String {
    let m = &f.memoria;
    [&m.sector, &m.topic, &m.project_scope]
        .iter()
        .filter_map(|c| c.as_deref().filter(|t| !t.is_empty()))
        .map(para_terminal)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Color de una similitud (los cortes de `search.js`).
fn color_de(p: &Paleta, sim: f64) -> &'static str {
    if sim >= 0.75 {
        p.green
    } else if sim >= 0.60 {
        p.yellow
    } else {
        p.gray
    }
}

/// El texto humano de los resultados (`printHumanResults`). `Err` es el fallo que en Node lanza
/// `toFixed` sobre una similitud nula (un anexo del grafo sin vector).
fn texto_humano(
    p: &Paleta,
    a: &Argumentos,
    top_k: f64,
    umbral: f64,
    total: i64,
    filas: &[FilaRecall],
) -> Result<String, String> {
    let cabecera = "═".repeat(ANCHO);
    let mut t = format!(
        "\n{b}{cabecera}{r}\n{b}  SUGO Engram — búsqueda asociativa{r}\n{b}{cabecera}{r}\n",
        b = p.bold,
        r = p.reset
    );
    t.push_str(&format!(
        "{d}  Consulta:{r}   \"{}\"\n{d}  Corpus:{r}     {total} memorias\n{d}  Top-k:{r}      {}\n{d}  Threshold:{r}  {}\n",
        a.consulta,
        numero_a_texto(top_k),
        numero_a_texto(umbral),
        d = p.dim,
        r = p.reset
    ));
    if let Some(s) = a.sector.as_deref().filter(|s| !s.is_empty()) {
        t.push_str(&format!(
            "{}  Sector:{}     {}\n",
            p.dim,
            p.reset,
            para_terminal(s)
        ));
    }
    if let Some(s) = a.topic.as_deref().filter(|s| !s.is_empty()) {
        t.push_str(&format!(
            "{}  Topic:{}      {}\n",
            p.dim,
            p.reset,
            para_terminal(s)
        ));
    }
    t.push('\n');
    let Some(primera) = filas.first() else {
        t.push_str(&format!(
            "{}Ningún spark por encima del umbral.{}\n{}Prueba a bajar --umbral o a reformular la consulta.{}\n\n",
            p.yellow, p.reset, p.dim, p.reset
        ));
        return Ok(t);
    };
    for (i, f) in filas.iter().enumerate() {
        let sim = f
            .similitud
            .ok_or("Cannot read properties of null (reading 'toFixed')")?;
        let meta = meta(f);
        let m = &f.memoria;
        t.push_str(&format!(
            "{b}#{}{r}  {}sim={}{r}  {d}id={}{}{r}\n",
            i + 1,
            color_de(p, sim),
            a_fijo_js(sim, 4),
            m.id.valor(),
            if meta.is_empty() {
                String::new()
            } else {
                format!("  {meta}")
            },
            b = p.bold,
            d = p.dim,
            r = p.reset
        ));
        t.push_str(&format!(
            "     {c}T:{r} {}\n     {c}L:{r} {}\n",
            para_terminal(&m.trigger),
            para_terminal_multilinea(&m.lesson),
            c = p.cyan,
            r = p.reset
        ));
        if let Some(e) = m.evidence.as_deref().filter(|e| !e.is_empty()) {
            t.push_str(&format!(
                "     {}E: {}{}\n",
                p.dim,
                para_terminal_multilinea(e),
                p.reset
            ));
        }
        t.push('\n');
    }
    let mayor = primera
        .similitud
        .ok_or("Cannot read properties of null (reading 'toFixed')")?;
    t.push_str(&format!("{}─{}", p.dim, p.reset).repeat(ANCHO));
    t.push('\n');
    t.push_str(&format!(
        "{} spark{}  ·  top similitud: {}{}{}\n\n",
        filas.len(),
        if filas.len() == 1 { "" } else { "s" },
        color_de(p, mayor),
        a_fijo_js(mayor, 4),
        p.reset
    ));
    Ok(t)
}

/// `Option` a JSON con `null` por ausencia.
fn opcion<T>(v: Option<T>, a_valor: impl FnOnce(T) -> Valor) -> Valor {
    v.map_or(Valor::Nulo, a_valor)
}

/// La fila como el `match` de `Retrieval.recall` serializado por `JSON.stringify`: mismas claves,
/// mismo orden. Los anexos del grafo llevan la forma que les da cada expansión (sin `type`,
/// `due_at` ni `cue_kind`, que su `SELECT` no lee) y sus campos de puente al final.
/// `entidades` dice si la expansión por entidad estaba encendida: solo entonces las filas del
/// ranking primario llevan `bridge_entity: null` (la que lo escribe es esa etapa).
fn fila_a_json(f: &FilaRecall, entidades: bool) -> Valor {
    let m = &f.memoria;
    let anexo = f.puente.is_some();
    let num = |n: i64| Valor::Numero(n as f64);
    let txt = |s: &Option<String>| opcion(s.clone(), Valor::Texto);
    let mut o = Objeto::new();
    o.insertar("id", Valor::Numero(m.id.valor() as f64));
    o.insertar("project_scope", txt(&m.project_scope));
    o.insertar("sector", txt(&m.sector));
    o.insertar("topic", txt(&m.topic));
    o.insertar("trigger", Valor::Texto(m.trigger.clone()));
    o.insertar("lesson", Valor::Texto(m.lesson.clone()));
    o.insertar("evidence", txt(&m.evidence));
    o.insertar("source_path", txt(&m.source_path));
    if !anexo {
        o.insertar("type", txt(&m.tipo));
        o.insertar("due_at", opcion(m.due_at, num));
        o.insertar("cue_kind", txt(&m.cue_kind));
    }
    o.insertar("created_at", num(m.created_at));
    o.insertar("created_at_iso", Valor::Texto(iso_desde_ms(m.created_at)));
    o.insertar("updated_at", num(m.updated_at));
    o.insertar("updated_at_iso", Valor::Texto(iso_desde_ms(m.updated_at)));
    o.insertar(
        "superseded_by",
        opcion(m.superseded_by, |i| Valor::Numero(i.valor() as f64)),
    );
    o.insertar("superseded_at", opcion(m.superseded_at, num));
    o.insertar("supersede_reason", txt(&m.supersede_reason));
    o.insertar("importance", opcion(m.importance, Valor::Numero));
    o.insertar("volatility", opcion(m.volatility, Valor::Numero));
    o.insertar(
        "interaction_richness",
        opcion(m.interaction_richness, Valor::Numero),
    );
    o.insertar("recall_count", opcion(m.recall_count, Valor::Numero));
    o.insertar("last_recalled_at", opcion(m.last_recalled_at, num));
    // `last_recalled_at ? iso : null`: un cero (o ausencia) no se pinta.
    o.insertar(
        "last_recalled_at_iso",
        opcion(m.last_recalled_at.filter(|t| *t != 0), |t| {
            Valor::Texto(iso_desde_ms(t))
        }),
    );
    o.insertar("last_seen_at", opcion(m.last_seen_at, num));
    o.insertar("last_useful_at", opcion(m.last_useful_at, num));
    o.insertar("generated_by_model", txt(&m.generated_by_model));
    o.insertar("generated_by_client", txt(&m.generated_by_client));
    o.insertar("generated_by_version", txt(&m.generated_by_version));
    o.insertar("generated_by_provider", txt(&m.generated_by_provider));
    o.insertar("distance", opcion(f.distancia, Valor::Numero));
    o.insertar("similarity", opcion(f.similitud, Valor::Numero));
    o.insertar("sim_lesson", opcion(f.sim_leccion, Valor::Numero));
    o.insertar("recency_score", opcion(f.recencia, Valor::Numero));
    o.insertar("rrf_score", opcion(f.rrf, Valor::Numero));
    o.insertar(
        "lex_rank",
        opcion(f.rango_lexico, |r| Valor::Numero(r.get() as f64)),
    );
    o.insertar("score", opcion(f.puntuacion, Valor::Numero));
    o.insertar("topic_boosted", Valor::Booleano(f.reforzado));
    if let Some(canal) = f.alcance {
        o.insertar("reached_by", Valor::Texto(canal.to_owned()));
    }
    match &f.puente {
        Some(crate::recall::Puente::Entidad {
            entidad,
            compartidas,
            idf,
        }) => {
            o.insertar("bridge_entity", Valor::Texto(entidad.clone()));
            o.insertar("shared_entities", num(*compartidas));
            o.insertar("bridge_idf", opcion(*idf, Valor::Numero));
        }
        Some(crate::recall::Puente::Semantico { similitud }) => {
            o.insertar("bridge_entity", Valor::Nulo);
            o.insertar("bridge_similarity", Valor::Numero(*similitud));
        }
        None if entidades && f.alcance.is_some() => o.insertar("bridge_entity", Valor::Nulo),
        None => {}
    }
    if let Some(en_top) = f.en_top_k_primario {
        o.insertar("in_primary_topk", Valor::Booleano(en_top));
    }
    if let Some(c) = &f.cadena {
        o.insertar("supersede_chain", c.a_json());
    }
    Valor::Objeto(o)
}

/// Un fallo: JSON `{"error": ...}` por stdout (como `search.js`) o línea en stderr. Código 1.
fn fallo(a: &Argumentos, m: &str, p: &Paleta, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    if a.json {
        let v = objeto([("error", Valor::Texto(m.to_owned()))]);
        let _ = writeln!(
            out,
            "{}",
            escribir(&v).unwrap_or_else(|_| "{\"error\":\"?\"}".to_owned())
        );
    } else {
        let _ = writeln!(err, "{}ERROR:{} {m}", p.red, p.reset);
    }
    1
}

/// Ejecuta la orden con `args` (lo que sigue a `buscar`).
pub fn ejecutar(
    args: &[String],
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let a = match GRAMATICA.leer(args, out, err) {
        Ok(l) => argumentos(&l),
        Err(codigo) => return codigo,
    };
    // `parseInt('')` es NaN pero `values['top-k'] ? ... : 15` deja el vacío en el defecto.
    let top_k = a
        .max
        .as_deref()
        .filter(|v| !v.is_empty())
        .map_or(TOP_K_POR_DEFECTO, analizar_entero_js);
    let umbral = a
        .umbral
        .as_deref()
        .map_or(UMBRAL_POR_DEFECTO, analizar_flotante_js);
    let Some(top_k_valido) = (top_k.is_finite() && top_k > 0.0 && top_k.fract() == 0.0)
        .then(|| NonZeroUsize::new(top_k.min(1.0e9) as usize))
        .flatten()
    else {
        let _ = writeln!(err, "{}--max debe ser entero positivo{}", p.red, p.reset);
        return 2;
    };
    if !(umbral.is_finite() && (0.0..=1.0).contains(&umbral)) {
        let _ = writeln!(err, "{}--umbral debe estar en [0, 1]{}", p.red, p.reset);
        return 2;
    }
    let ruta = match resolver_ruta(a.db.as_deref(), entorno, err) {
        Ok(r) => r,
        // La base ausente es un fallo de entorno, no de uso: el 3 de las órdenes de consola.
        Err(_) => return 3,
    };
    let (mut almacen, _) = match abrir_en(&ruta, ModoAlmacen::Mantenimiento, entorno) {
        Ok(x) => x,
        Err(e) => return fallo(&a, &e.to_string(), p, out, err),
    };
    let total = match almacen.leer(|l| estadisticas(l, false)) {
        Ok(s) => s.total,
        Err(e) => return fallo(&a, &e.to_string(), p, out, err),
    };
    // Corpus vacío: se dice ANTES de cargar el modelo (embeber para nada costaría segundos).
    if total == 0 {
        if a.json {
            let _ = writeln!(out, "[]");
        } else {
            let _ = write!(
                out,
                "{}Corpus vacío.{}\nUsa {}{}{} para sembrar la BD o llama a la tool MCP `remember` desde un cliente compatible.\n\n",
                p.yellow,
                p.reset,
                p.cyan,
                entorno.orden("almacen migrar"),
                p.reset
            );
        }
        return 0;
    }
    let opciones = OpcionesRecall {
        top_k: Some(top_k_valido),
        umbral: Some(umbral),
        sector: a.sector.clone().filter(|s| !s.is_empty()),
        topic: a.topic.clone().filter(|s| !s.is_empty()),
        ..OpcionesRecall::default()
    };
    let entorno_recall =
        EntornoRecall::nuevo(entorno.config.clone(), (entorno.umbrales_organicos)());
    let ahora = (entorno.reloj)();
    let mut respuesta = match recuperar(
        &mut almacen,
        entorno.consultas,
        &a.consulta,
        &opciones,
        &entorno_recall,
        ahora,
    ) {
        Ok(r) => r,
        Err(e) => return fallo(&a, &e.to_string(), p, out, err),
    };
    // Una búsqueda imprime todo lo que devuelve el motor: todo es servido y cuenta.
    if let Err(e) = refrescar_servidas(
        &mut almacen,
        &mut respuesta.filas,
        &opciones,
        &entorno_recall,
        ahora,
    ) {
        return fallo(&a, &e.to_string(), p, out, err);
    }
    if a.json {
        let entidades = resolver_expansion(&opciones.expansion, entorno.config).entidades;
        let lista = Valor::Lista(
            respuesta
                .filas
                .iter()
                .map(|f| fila_a_json(f, entidades))
                .collect(),
        );
        let _ = writeln!(
            out,
            "{}",
            escribir_sangrado(&lista).unwrap_or_else(|_| "[]".to_owned())
        );
        return 0;
    }
    match texto_humano(p, &a, top_k, umbral, total, &respuesta.filas) {
        Ok(t) => {
            let _ = write!(out, "{t}");
            0
        }
        Err(m) => fallo(&a, &m, p, out, err),
    }
}

/// Punto de entrada del ejecutable: el entorno real y los flujos del proceso.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    con_entorno_de_proceso(|entorno, out, err| ejecutar(args, entorno, out, err))
}
