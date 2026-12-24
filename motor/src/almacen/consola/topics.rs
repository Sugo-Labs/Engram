//! `engram almacen topics [--fusionar <viejo> <nuevo>] [--json] [--db ruta]`: vocabulario de
//! topics (porte de `bin/topics.js`). Sin `--fusionar` lista la distribución y PROPONE las
//! fusiones de topics casi duplicados; no toca nada. Con `--fusionar` reasigna el topic de todas
//! las memorias de `<viejo>` a `<nuevo>` (la firma es del dueño: el juez es humano).
//!
//! Cáscara fina: la detección de clusters es de `vocabulario::topics` y la escritura de
//! `almacen::fusion_topics`; aquí solo se analizan argumentos y se presenta.
//!
//! Códigos de salida (los de Node, que los scripts usan como señal): 0 sin clusters o fusión
//! hecha, 1 hay clusters que revisar, 2 error de uso, 3 error de ejecución.

use crate::saneado::para_terminal;
use std::io::Write;
use std::path::PathBuf;

use super::presentar::linea_json_sangrada;
use super::{abrir_en, resolver_ruta, Entorno};
use crate::almacen::estadisticas::conteos_de_topics;
use crate::almacen::fusion_topics::{fusionar_topics, ResumenFusion};
use crate::almacen::ModoAlmacen;
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Valor};
use crate::vocabulario::topics::{detectar_clusters_de_topics, ClusterDeTopics, ConteoDeTopic};

/// Declaración de la suborden: de aquí salen la lectura de argumentos y la ayuda.
pub(super) static GRAMATICA: Gramatica = Gramatica::nueva(
    "almacen topics",
    "Vocabulario de topics: distribución, clusters casi duplicados y --fusionar <viejo> <nuevo>.",
)
.con_detalle("Sin --fusionar lista la distribución y PROPONE las fusiones; no toca nada.")
.con_opciones(&[Opcion::operandos(
    "fusionar",
    &["viejo", "nuevo"],
    "Reasigna el topic (metadato) de las memorias de <viejo> a <nuevo>.",
)])
.con_pie(
    "Códigos de salida:
  0  OK, sin clusters (o --fusionar aplicado)
  1  OK, clusters detectados (revisar)
  2  Error de argumentos
  3  Error de ejecución",
);

/// Argumentos ya analizados.
struct Argumentos {
    /// Operandos de `--fusionar` (viejo, nuevo), si se pidió.
    fusionar: Option<(String, String)>,
    json: bool,
    db: Option<PathBuf>,
}

/// `--fusionar` toma sus DOS operandos tal cual (un topic puede empezar por guion y, tras
/// normalizar, quedar vacío: caso que la regla de fusión rechaza con su propio mensaje); aquí solo
/// se descartan los vacíos, como Node.
fn argumentos(l: &Leidos) -> Result<Argumentos, String> {
    let fusionar = if l.hay("fusionar") {
        let operandos: Vec<&str> = l.valores("fusionar").collect();
        match operandos[..] {
            [viejo, nuevo] if !viejo.is_empty() && !nuevo.is_empty() => {
                Some((viejo.to_owned(), nuevo.to_owned()))
            }
            _ => return Err("--fusionar requiere DOS operandos: <viejo> <nuevo>".to_owned()),
        }
    } else {
        None
    };
    Ok(Argumentos {
        fusionar,
        json: l.hay("json"),
        db: l.valor("db").map(PathBuf::from),
    })
}

fn json_conteo(c: &ConteoDeTopic) -> Valor {
    objeto([
        ("topic", Valor::Texto(c.topic.clone())),
        ("n", Valor::Numero(c.n as f64)),
    ])
}

/// El JSON de la distribución y los clusters (`{topics, clusters}`).
fn json_listado(cuentas: &[ConteoDeTopic], clusters: &[ClusterDeTopics]) -> Valor {
    objeto([
        (
            "topics",
            Valor::Lista(cuentas.iter().map(json_conteo).collect()),
        ),
        (
            "clusters",
            Valor::Lista(
                clusters
                    .iter()
                    .map(|c| {
                        objeto([
                            ("stem", Valor::Texto(c.raiz.clone())),
                            ("total", Valor::Numero(c.total as f64)),
                            (
                                "topics",
                                Valor::Lista(c.topics.iter().map(json_conteo).collect()),
                            ),
                        ])
                    })
                    .collect(),
            ),
        ),
    ])
}

/// Texto humano del listado (acaba en un solo salto de línea, como el de Node). `fusionar` es cómo
/// se teclea `engram almacen topics --fusionar` en este equipo.
fn texto_listado(
    cuentas: &[ConteoDeTopic],
    clusters: &[ClusterDeTopics],
    fusionar: &str,
) -> String {
    let mut o: Vec<String> = vec![
        String::new(),
        "🏷️ SUGO Engram — topics · distribución y clusters de casi-duplicados".to_owned(),
        "═".repeat(64),
        String::new(),
        format!("  Topics distintos (activos): {}", cuentas.len()),
        format!("  Clusters candidatos a fusión: {}", clusters.len()),
        String::new(),
        "Distribución (nº de Sparks por topic)".to_owned(),
        "─".repeat(64),
    ];
    if cuentas.is_empty() {
        o.push("  (sin topics)".to_owned());
    } else {
        for c in cuentas {
            o.push(format!("  {:>4}  {}", c.n, para_terminal(&c.topic)));
        }
    }
    o.push(String::new());
    if clusters.is_empty() {
        o.push("  ✓ Sin clusters de casi-duplicados. El vocabulario está limpio.".to_owned());
        o.push(String::new());
        return o.join("\n");
    }
    o.push("Clusters de casi-duplicados (propuesta de fusión)".to_owned());
    o.push("─".repeat(64));
    for (i, cl) in clusters.iter().enumerate() {
        o.push(format!(
            "Cluster {}  ·  {} topics  ·  {} Sparks  ·  destino sugerido: «{}»",
            i + 1,
            cl.topics.len(),
            cl.total,
            para_terminal(&cl.raiz)
        ));
        for t in &cl.topics {
            let marca = if t.topic == cl.raiz { "→" } else { " " };
            o.push(format!(
                "    {marca} «{}» ({})",
                para_terminal(&t.topic),
                t.n
            ));
        }
        for t in cl.topics.iter().filter(|t| t.topic != cl.raiz) {
            // El topic es texto libre de la base y esta línea se pega en un terminal: con comillas,
            // `$`, `` ` ``, `\` o controles ejecutaría lo que el topic diga (en comillas dobles
            // el shell expande `$(..)` y los acentos graves). No se escapa porque cada shell
            // (POSIX, PowerShell, cmd) escapa distinto: se avisa y se fusiona a mano.
            if apto_para_pegar(&t.topic) && apto_para_pegar(&cl.raiz) {
                o.push(format!("      {fusionar} \"{}\" \"{}\"", t.topic, cl.raiz));
            } else {
                o.push(format!(
                    "      # «{}»: lleva caracteres que un terminal interpretaría; fusiónalo a mano",
                    para_terminal(&t.topic)
                ));
            }
        }
        o.push(String::new());
    }
    o.extend(
        [
            "Cómo actuar",
            "───────────",
            "  · La fusión SEMÁNTICA la firmas TÚ (el juez es humano, como supersede).",
            "  · `--fusionar` reasigna el metadato topic; NO toca embeddings ni supersede.",
            "  · Revisa cada cluster: puede que dos «variantes» sean topics legítimos distintos.",
            "",
        ]
        .map(str::to_owned),
    );
    o.join("\n")
}

/// ¿Se puede pegar `topic` entre comillas dobles en cualquier shell sin que se interprete?
fn apto_para_pegar(topic: &str) -> bool {
    !topic
        .chars()
        .any(|c| c.is_control() || matches!(c, '"' | '$' | '`' | '\\' | '%' | '!'))
}

fn texto_fusion(r: &ResumenFusion) -> String {
    if r.movidas > 0 {
        format!(
            "\n✅ Fusionado: {} Spark(s) «{}» → «{}».\n\n",
            r.movidas, r.origen, r.destino
        )
    } else {
        format!(
            "\n· Nada que fusionar: no había Sparks con topic «{}».\n\n",
            r.origen
        )
    }
}

fn json_fusion(r: &ResumenFusion) -> Valor {
    objeto([
        ("from", Valor::Texto(r.origen.clone())),
        ("to", Valor::Texto(r.destino.clone())),
        ("moved", Valor::Numero(r.movidas as f64)),
    ])
}

/// Ejecuta la orden.
pub(super) fn ejecutar(
    l: &Leidos,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let a = match argumentos(l) {
        Ok(a) => a,
        Err(m) => return GRAMATICA.rechazar(err, &m),
    };
    let ruta = match resolver_ruta(a.db.as_deref(), entorno, err) {
        Ok(r) => r,
        // Un fallo de entorno (base ausente) es de ejecución, no de uso: el 3 de Node.
        Err(_) => return 3,
    };
    match trabajar(&a, &ruta, entorno, out) {
        Ok(codigo) => codigo,
        Err(e) => {
            let _ = writeln!(err, "{}✗{} {e}", p.red, p.reset);
            3
        }
    }
}

fn trabajar(
    a: &Argumentos,
    ruta: &std::path::Path,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
) -> Result<i32, ErrorAlmacen> {
    if let Some((viejo, nuevo)) = &a.fusionar {
        let (mut almacen, _) = abrir_en(ruta, ModoAlmacen::Mantenimiento, entorno)?;
        // Una sola transacción: o se reasignan todas o ninguna (en Node era un UPDATE suelto).
        let r = almacen.escribir(|t| fusionar_topics(t, viejo, nuevo))?;
        let _ = if a.json {
            writeln!(out, "{}", linea_json_sangrada(&json_fusion(&r)))
        } else {
            write!(out, "{}", texto_fusion(&r))
        };
        return Ok(0);
    }
    let (mut almacen, _) = abrir_en(ruta, ModoAlmacen::SoloLectura, entorno)?;
    let cuentas = almacen.leer(conteos_de_topics)?;
    let clusters = detectar_clusters_de_topics(&cuentas);
    let _ = if a.json {
        writeln!(
            out,
            "{}",
            linea_json_sangrada(&json_listado(&cuentas, &clusters))
        )
    } else {
        let fusionar = entorno.orden("almacen topics --fusionar");
        write!(out, "{}", texto_listado(&cuentas, &clusters, &fusionar))
    };
    Ok(i32::from(!clusters.is_empty()))
}

#[cfg(test)]
mod pruebas_de_pegado {
    use super::apto_para_pegar;

    #[test]
    fn un_topic_con_metacaracteres_de_shell_no_se_ofrece_para_pegar() {
        assert!(apto_para_pegar("sugo-cache"));
        for malo in [
            "a\"b",
            "$(x)",
            "`x`",
            r"a\b",
            "a\nb",
            "\u{1b}[31m",
            "%PATH%",
        ] {
            assert!(!apto_para_pegar(malo), "{malo:?}");
        }
    }
}
