#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de `recall::anclajes` contra `src/organic-config.js` de Node (importado en
//! solo lectura): derivación de umbrales desde ficheros de anclajes reales en carpetas
//! temporales (medido, seed, ausentes, corruptos, con y sin A3) y las puertas gobernadas por el
//! entorno (flag, backend activo, diales del hook, bandas) sobre el seed versionado del
//! repositorio. Casos fijos de cada rama y cientos al azar de semilla fija.
//!
//! Divergencia D-580: el semilla del repositorio trae anclajes CORTOS (A1c/A2c) y con ellos el
//! suelo y los esfuerzos del `recall` (`effort_*`) se derivan de ellos, no de A1/A2 como en Node.
//! La prueba del semilla exige igualdad en todo lo demás (base y diales del hook, bandas, escritura,
//! grafo: lo que D-580 no mueve) y en `effort_*` comprueba la forma de Rust. Los ficheros al azar
//! no traen cortos y siguen igualando a Node en todo, `effort_*` incluido.
//!
//! Oráculo CONGELADO: `tests/datos/anclajes_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Las carpetas de los casos viajan como árbol y sus rutas como la marca `{{RAIZ}}`. Ya no lanza
//! `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369): se edita a
//! propósito revisando el diff. Plataforma: independiente.

mod comun;

const ORACULO: &str = "anclajes_diferencial_node.json";

use comun::congelado::{evaluar_modulo, evaluar_modulo_en};
use comun::{dir_temporal, primera_diferencia, raiz_repo, Azar};
use engram_motor::config::Config;
use engram_motor::json::{Objeto, Valor};
use engram_motor::recall::anclajes::{
    backend_activo, bandas_del_backend, diales_del_hook, organico_activo, reiniciar_cache,
    umbrales_del_backend, umbrales_organicos,
};
use engram_motor::recall::Umbrales;

/// Campos de [`Umbrales`] que D-580 deriva de los anclajes cortos y que por tanto divergen de Node.
const CAMPOS_D580: [&str; 3] = ["effort_low", "effort_medium", "effort_max"];

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}
fn n(x: f64) -> Valor {
    Valor::Numero(x)
}
fn b(x: bool) -> Valor {
    Valor::Booleano(x)
}
fn obj(pares: Vec<(&str, Valor)>) -> Valor {
    Valor::Objeto(Objeto::desde_pares(
        pares.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    ))
}
fn lista<I: IntoIterator<Item = Valor>>(v: I) -> Valor {
    Valor::Lista(v.into_iter().collect())
}

/// Los umbrales con los nombres con los que los serializa Node.
fn umbrales_a_valor(u: Option<Umbrales>) -> Valor {
    let Some(u) = u else {
        return Valor::Nulo;
    };
    obj(vec![
        ("base", n(u.base)),
        ("effort_medium", n(u.recall.esfuerzo_medio)),
        ("effort_low", n(u.recall.esfuerzo_bajo)),
        ("effort_max", n(u.recall.esfuerzo_maximo)),
        ("noise_thr", n(u.umbral_ruido)),
        ("strong_thr", n(u.umbral_fuerte)),
        ("adaptive_strict", n(u.estricto_adaptativo)),
        ("dedup", n(u.duplicado)),
        ("propose_reflection", n(u.proponer_reflexion)),
        ("contradictions", n(u.contradicciones)),
        ("semantic_edges", n(u.aristas_semanticas)),
        ("band_delta", n(u.delta_banda)),
        ("band_floor", n(u.suelo_banda)),
    ])
}

fn resumen_json(a: &mut Azar) -> String {
    let mut v: Vec<f64> = (0..6)
        .map(|_| (a.hasta(10_000) as f64) / 10_000.0)
        .collect();
    v.sort_by(|x, y| x.partial_cmp(y).unwrap());
    // mean, p10, p50, p90, p95, p99 (crecientes salvo la media, que es una más).
    format!(
        r#"{{"mean":{},"p10":{},"p50":{},"p90":{},"p95":{},"p99":{}}}"#,
        v[2], v[0], v[1], v[3], v[4], v[5]
    )
}

/// Contenido de un fichero de anclajes al azar: válido (con o sin A3), a medias o roto.
fn contenido_azar(a: &mut Azar) -> String {
    match a.hasta(10) {
        0 => "{".to_string(),
        1 => String::new(),
        2 => "[]".to_string(),
        3 => "null".to_string(),
        4 => format!(r#"{{"A1_ruido":{}}}"#, resumen_json(a)),
        5 => format!(r#"{{"A2_relevante":{}}}"#, resumen_json(a)),
        6 => format!(
            r#"{{"A1_ruido":{},"A2_relevante":{},"A3_relacionado":null}}"#,
            resumen_json(a),
            resumen_json(a)
        ),
        7 => format!(
            r#"{{"A1_ruido":{},"A2_relevante":{},"A3_relacionado":{}}}"#,
            resumen_json(a),
            resumen_json(a),
            resumen_json(a)
        ),
        _ => format!(
            r#"{{"A1_ruido":{},"A2_relevante":{}}}"#,
            resumen_json(a),
            resumen_json(a)
        ),
    }
}

#[test]
fn derivacion_desde_ficheros_igual_que_node() {
    let mut a = Azar::new(0xA4C1_0001);
    let raiz = dir_temporal("anclajes");
    let backends = ["qwen-gguf", "e5", "x", ""];
    let mut casos = Vec::new();
    for i in 0..500 {
        let dir = raiz.join(format!("c{i}"));
        std::fs::create_dir_all(&dir).unwrap();
        let backend = *a.elegir(&backends);
        for sufijo in [".json", ".default.json"] {
            if a.chance(70) {
                std::fs::write(
                    dir.join(format!("anchors-{backend}{sufijo}")),
                    contenido_azar(&mut a),
                )
                .unwrap();
            }
        }
        // Una carpeta con el nombre de un candidato: existe pero no se puede leer.
        if a.chance(5) {
            let _ = std::fs::create_dir_all(dir.join(format!("anchors-{backend}.json")));
        }
        casos.push((backend.to_string(), dir));
    }
    let nodo = evaluar_modulo_en(
        ORACULO,
        "src/organic-config.js",
        "return m.thresholdsForBackend(caso.backend, caso.dir);",
        &lista(
            casos
                .iter()
                .map(|(bk, d)| obj(vec![("backend", t(bk)), ("dir", t(d.to_str().unwrap()))])),
        ),
        &raiz,
        false,
    );
    let nodo = nodo.como_lista().unwrap();
    reiniciar_cache();
    let mut con = 0;
    for ((bk, d), esperado) in casos.iter().zip(nodo.iter()) {
        let propio = umbrales_a_valor(umbrales_del_backend(bk, d));
        if !propio.es_nulo() {
            con += 1;
        }
        if let Some(df) = primera_diferencia(&propio, esperado) {
            panic!("backend {bk:?} en {}: {df}", d.display());
        }
    }
    // Sanidad: hubo casos con y sin umbrales.
    assert!(con > 80 && con < casos.len() - 80, "{con}");
    let _ = std::fs::remove_dir_all(&raiz);
}

#[test]
fn puertas_del_entorno_sobre_el_seed_real_igual_que_node() {
    let raiz = raiz_repo();
    let dir = raiz.join("data");
    let flags: [Option<&str>; 8] = [
        None,
        Some("1"),
        Some("true"),
        Some("TRUE"),
        Some("0"),
        Some(""),
        Some(" 1"),
        Some("yes"),
    ];
    let backends: [Option<&str>; 5] = [None, Some(""), Some("qwen-gguf"), Some("e5"), Some("otro")];
    let mut casos = Vec::new();
    let mut esperados = Vec::new();
    for f in flags {
        for bk in backends {
            let mut pares = vec![];
            if let Some(v) = f {
                pares.push(("ENGRAM_ORGANIC_THRESHOLDS", v));
            }
            if let Some(v) = bk {
                pares.push(("ENGRAM_EMBEDDING_BACKEND", v));
            }
            casos.push(obj(vec![
                ("flag", f.map_or(Valor::Nulo, t)),
                ("backend", bk.map_or(Valor::Nulo, t)),
            ]));
            let config = Config::desde_pares(pares);
            let bandas = bandas_del_backend(&config, &dir).map_or(Valor::Nulo, |bs| {
                lista(bs.iter().map(|x| {
                    obj(vec![
                        ("label", t(&x.etiqueta)),
                        ("lo", n(x.lo)),
                        ("hi", n(x.hi)),
                    ])
                }))
            });
            let diales = diales_del_hook(&config, &dir).map_or(Valor::Nulo, |d| {
                obj(vec![
                    ("threshold", n(d.umbral)),
                    ("strong_thr", n(d.umbral_fuerte)),
                    ("noise_thr", n(d.umbral_ruido)),
                ])
            });
            esperados.push(obj(vec![
                ("activo", b(organico_activo(&config))),
                ("backend", t(&backend_activo(&config))),
                (
                    "organicos",
                    umbrales_a_valor(umbrales_organicos(&config, &dir)),
                ),
                ("diales", diales),
                ("bandas", bandas),
            ]));
        }
    }
    let nodo = evaluar_modulo(
        ORACULO,
        "src/organic-config.js",
        "if (caso.flag === null) delete process.env.ENGRAM_ORGANIC_THRESHOLDS; else process.env.ENGRAM_ORGANIC_THRESHOLDS = caso.flag; \
         if (caso.backend === null) delete process.env.ENGRAM_EMBEDDING_BACKEND; else process.env.ENGRAM_EMBEDDING_BACKEND = caso.backend; \
         return { activo: m.organicEnabled(), backend: m.activeBackend(), organicos: m.organicThresholds(), \
         diales: m.hookThresholdDefaults(), bandas: m.simBandsForBackend() };",
        &lista(casos),
    );
    // D-580: los `effort_*` del semilla con cortos divergen a propósito; se cotejan aparte.
    let (esperado, nodo) = (lista(esperados), nodo);
    let (propios, de_node) = (esperado.como_lista().unwrap(), nodo.como_lista().unwrap());
    let sin_esfuerzos = |casos: &[Valor]| -> Valor {
        lista(casos.iter().map(|c| {
            let mut c = c.clone();
            if let Valor::Objeto(o) = &mut c {
                if let Some(Valor::Objeto(u)) = o.obtener_mut("organicos") {
                    for k in CAMPOS_D580 {
                        u.eliminar(k);
                    }
                }
            }
            c
        }))
    };
    if let Some(d) = primera_diferencia(&sin_esfuerzos(propios), &sin_esfuerzos(de_node)) {
        panic!("{d}");
    }
    let mut con_cortos = 0;
    for (p, e) in propios.iter().zip(de_node) {
        let (Some(p), Some(e)) = (p.campo("organicos"), e.campo("organicos")) else {
            continue;
        };
        let num = |u: &Valor, k: &str| u.campo(k).and_then(Valor::como_numero).unwrap();
        // El suelo del recall con cortos queda por debajo del de Node, y el orden de estrictez se
        // conserva: max <= medio <= bajo.
        if !p.es_nulo() && !e.es_nulo() {
            con_cortos += 1;
            assert!(num(p, "effort_medium") < num(e, "effort_medium"), "{p:?}");
            assert!(num(p, "effort_max") <= num(p, "effort_medium"));
            assert!(num(p, "effort_medium") <= num(p, "effort_low"));
        }
    }
    assert!(
        con_cortos > 0,
        "el semilla del repositorio debe traer cortos"
    );
    // Sanidad: el seed real existe y alimenta al menos las puertas del backend por defecto.
    let con_organicos = esperado
        .como_lista()
        .unwrap()
        .iter()
        .filter(|c| c.campo("organicos").is_some_and(|o| !o.es_nulo()))
        .count();
    assert!(con_organicos > 0);
}
