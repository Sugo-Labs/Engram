#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de `recall` contra `src/adaptive-floor.js`, `src/auto-depth.js`,
//! `src/organic-thresholds.js` y `src/effort.js` de Node (importados en solo lectura). Cada
//! función recibe casos fijos de cada rama y miles al azar con semilla fija.
//!
//! Oráculo CONGELADO: `tests/datos/recall_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Ya no lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369):
//! se edita a propósito revisando el diff. Plataforma: independiente.

mod comun;

const ORACULO: &str = "recall_diferencial_node.json";

use comun::congelado::evaluar_modulo;
use comun::Azar;
use engram_motor::catalogo::entorno_de_node::{traducir, Traduccion};
use engram_motor::config::Config;
use engram_motor::error::ErrorOpcionRecall;
use engram_motor::json::{escribir, Objeto, Valor};
use engram_motor::recall::{
    aplicar_piso_adaptativo, bandas_de_similitud, decidir_profundidad_auto, derivar_umbrales,
    normalizar_opcion_adaptativa, percentil, presets_organicos, presets_predeterminados,
    resolver_config_profundidad, resolver_esfuerzo, resumir, separacion_de_bandas, ConId,
    ConProximidad, ConfigProfundidad, EstadoPersistido, MandosRecall, OpcionesProfundidad, Resumen,
    Umbrales,
};

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}
fn n(x: f64) -> Valor {
    Valor::Numero(x)
}
fn lista<I: IntoIterator<Item = Valor>>(v: I) -> Valor {
    Valor::Lista(v.into_iter().collect())
}
fn obj(pares: Vec<(&str, Valor)>) -> Valor {
    Valor::Objeto(Objeto::desde_pares(
        pares.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    ))
}

/// `null` de JSON ↔ `NaN` (así serializa Node los no finitos).
fn doble(v: &Valor) -> f64 {
    v.como_numero().unwrap_or(f64::NAN)
}

/// Igualdad de dobles que trata `NaN == NaN`.
fn mismo(a: f64, b: f64) -> bool {
    (a.is_nan() && b.is_nan()) || a == b
}

/// Forma canónica de un valor con las claves de los objetos ordenadas (el orden de inserción
/// de los mandos no es parte del contrato).
fn canon(v: &Valor) -> String {
    match v {
        Valor::Objeto(o) => {
            let mut e: Vec<(&str, String)> = o.iter().map(|(k, x)| (k, canon(x))).collect();
            e.sort();
            format!(
                "{{{}}}",
                e.iter()
                    .map(|(k, x)| format!("{k}:{x}"))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        }
        Valor::Lista(l) => format!("[{}]", l.iter().map(canon).collect::<Vec<_>>().join(",")),
        otro => escribir(otro).unwrap(),
    }
}

// ───────────────────────── umbrales orgánicos ─────────────────────────

fn distribuciones(az: &mut Azar, cuantas: usize) -> Vec<Vec<f64>> {
    (0..cuantas)
        .map(|_| {
            let len = az.hasta(40);
            let decimales = [1.0, 100.0, 10_000.0, 1_000_000.0][az.hasta(4)];
            (0..len)
                .map(|_| {
                    // Valores repetidos a propósito para empates en los percentiles.
                    let v = az.hasta(1000) as f64 / 1000.0;
                    (v * decimales).round() / decimales
                })
                .collect()
        })
        .collect()
}

#[test]
fn percentiles_y_resumen_como_node() {
    let mut az = Azar::new(0x5EED_0601);
    let mut casos = distribuciones(&mut az, 3000);
    casos.push(vec![]);
    casos.push(vec![0.5]);
    casos.push(vec![0.12345, 0.12355, 0.00005, 0.00015, 0.99995]);
    let entrada = lista(casos.iter().map(|c| lista(c.iter().map(|x| n(*x)))));
    let esperado = evaluar_modulo(
        ORACULO,
        "src/organic-thresholds.js",
        "return { p: [0, 0.1, 0.5, 0.9, 0.95, 0.99, 1].map(p => m.percentile(caso, p)), s: caso.length ? m.summarize(caso) : null };",
        &entrada,
    );
    for (c, e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        let ps = e.campo("p").unwrap().como_lista().unwrap();
        for (p, x) in [0.0, 0.1, 0.5, 0.9, 0.95, 0.99, 1.0].iter().zip(ps) {
            assert!(mismo(percentil(c, *p), doble(x)), "percentil {p} de {c:?}");
        }
        if let Some(s) = e.campo("s").filter(|s| !s.es_nulo()) {
            let r = resumir(c);
            for (campo, propio) in [
                ("mean", r.media),
                ("p10", r.p10),
                ("p50", r.p50),
                ("p90", r.p90),
                ("p95", r.p95),
                ("p99", r.p99),
            ] {
                assert!(
                    mismo(propio, doble(s.campo(campo).unwrap())),
                    "{campo} de {c:?}"
                );
            }
        }
    }
}

#[test]
fn separacion_de_bandas_como_node() {
    let mut az = Azar::new(0x5EED_0602);
    let pares: Vec<(f64, f64)> = (0..3000)
        .map(|_| {
            (
                az.hasta(100_000) as f64 / 100_000.0,
                az.hasta(100_000) as f64 / 100_000.0,
            )
        })
        .collect();
    let entrada = lista(pares.iter().map(|(a, b)| lista([n(*a), n(*b)])));
    let r = evaluar_modulo(
        ORACULO,
        "src/organic-thresholds.js",
        "return m.bandsSeparation({ p50: caso[0] }, { p95: caso[1] });",
        &entrada,
    );
    for ((a, b), e) in pares.iter().zip(r.como_lista().unwrap()) {
        let s = separacion_de_bandas(*a, *b);
        assert_eq!(
            s.separable,
            e.campo("separable").unwrap().como_booleano().unwrap()
        );
        assert!(
            mismo(s.margen, doble(e.campo("margin").unwrap())),
            "margen {a} {b}"
        );
    }
}

fn resumen_al_azar(az: &mut Azar) -> Resumen {
    let mut v: Vec<f64> = (0..6).map(|_| az.hasta(10_000) as f64 / 10_000.0).collect();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    // A veces dos cortes iguales, para llegar al descarte de bandas no crecientes.
    if az.chance(20) {
        v[3] = v[2];
    }
    Resumen {
        media: v[0],
        p10: v[0],
        p50: v[1],
        p90: v[2],
        p95: v[3],
        p99: v[4],
    }
}

fn resumen_a_valor(r: &Resumen) -> Valor {
    obj(vec![
        ("mean", n(r.media)),
        ("p10", n(r.p10)),
        ("p50", n(r.p50)),
        ("p90", n(r.p90)),
        ("p95", n(r.p95)),
        ("p99", n(r.p99)),
    ])
}

fn campos_umbrales(u: &Umbrales) -> [(&'static str, f64); 13] {
    [
        ("base", u.base),
        ("effort_low", u.recall.esfuerzo_bajo),
        ("effort_medium", u.recall.esfuerzo_medio),
        ("effort_max", u.recall.esfuerzo_maximo),
        ("noise_thr", u.umbral_ruido),
        ("strong_thr", u.umbral_fuerte),
        ("adaptive_strict", u.estricto_adaptativo),
        ("dedup", u.duplicado),
        ("propose_reflection", u.proponer_reflexion),
        ("contradictions", u.contradicciones),
        ("semantic_edges", u.aristas_semanticas),
        ("band_delta", u.delta_banda),
        ("band_floor", u.suelo_banda),
    ]
}

#[test]
fn derivacion_de_umbrales_y_bandas_como_node() {
    let mut az = Azar::new(0x5EED_0603);
    let casos: Vec<(Resumen, Resumen, Option<Resumen>)> = (0..3000)
        .map(|_| {
            let a3 = az.chance(50).then(|| resumen_al_azar(&mut az));
            (resumen_al_azar(&mut az), resumen_al_azar(&mut az), a3)
        })
        .collect();
    let entrada = lista(casos.iter().map(|(a1, a2, a3)| {
        lista([
            resumen_a_valor(a1),
            resumen_a_valor(a2),
            a3.as_ref().map_or(Valor::Nulo, resumen_a_valor),
        ])
    }));
    let esperado = evaluar_modulo(
        ORACULO,
        "src/organic-thresholds.js",
        "const t = m.deriveThresholds(caso[0], caso[1], caso[2]); return { t, bandas: m.deriveSimBands(t) };",
        &entrada,
    );
    let mut con_descarte = 0;
    for ((a1, a2, a3), e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        // Sin anclajes cortos (D-580 es solo de Rust): el bloque `recall` sale de las fórmulas de
        // Node y todos los campos coinciden.
        let u = derivar_umbrales(a1, a2, a3.as_ref(), None);
        let tn = e.campo("t").unwrap();
        for (nombre, propio) in campos_umbrales(&u) {
            assert!(mismo(propio, doble(tn.campo(nombre).unwrap())), "{nombre}");
        }
        let propias = bandas_de_similitud(&u);
        let nodo = e.campo("bandas").unwrap().como_lista().unwrap();
        assert_eq!(propias.len(), nodo.len(), "bandas de {u:?}");
        con_descarte += usize::from(propias.len() < 4);
        for (p, x) in propias.iter().zip(nodo) {
            assert_eq!(p.etiqueta, x.campo("label").unwrap().como_texto().unwrap());
            assert_eq!(p.lo, doble(x.campo("lo").unwrap()));
            assert_eq!(p.hi, doble(x.campo("hi").unwrap()));
        }
    }
    assert!(
        con_descarte > 50,
        "la muestra debe descartar cortes ({con_descarte})"
    );
}

// ───────────────────────── piso adaptativo ─────────────────────────

#[derive(Clone, Debug, PartialEq)]
struct Fila {
    id: i64,
    sim: f64,
    lec: Option<f64>,
}

impl ConId for Fila {
    fn id(&self) -> i64 {
        self.id
    }
}

impl ConProximidad for Fila {
    fn similitud(&self) -> f64 {
        self.sim
    }
    fn sim_leccion(&self) -> Option<f64> {
        self.lec
    }
}

fn fila_a_valor(f: &Fila) -> Valor {
    let mut pares = vec![("id", n(f.id as f64)), ("similarity", n(f.sim))];
    if let Some(l) = f.lec {
        pares.push(("sim_lesson", n(l)));
    }
    obj(pares)
}

fn filas_al_azar(az: &mut Azar) -> Vec<Fila> {
    let cuantas = az.hasta(14);
    (0..cuantas)
        .map(|i| Fila {
            // Un 10 % de ids repetidos: Node reconoce por id y dos filas con el mismo id van juntas.
            id: if az.chance(10) { 1 } else { i as i64 + 1 },
            // Pocos valores distintos para forzar empates de proximidad y probar la estabilidad.
            sim: [0.3, 0.5, 0.5, 0.7, 0.85, 0.9, 0.9, 0.95][az.hasta(8)],
            lec: az.chance(40).then(|| [0.2, 0.6, 0.9, 0.95][az.hasta(4)]),
        })
        .collect()
}

#[test]
fn piso_adaptativo_como_node() {
    let mut az = Azar::new(0x5EED_0604);
    let casos: Vec<(Vec<Fila>, f64, usize)> = (0..6000)
        .map(|_| {
            (
                filas_al_azar(&mut az),
                [0.5, 0.7, 0.9, 1.0][az.hasta(4)],
                az.hasta(7),
            )
        })
        .collect();
    let entrada = lista(
        casos
            .iter()
            .map(|(f, s, nn)| lista([lista(f.iter().map(fila_a_valor)), n(*s), n(*nn as f64)])),
    );
    let esperado = evaluar_modulo(
        ORACULO,
        "src/adaptive-floor.js",
        "return m.applyAdaptiveFloor(caso[0], { strict: caso[1], target_n: caso[2] }).map(r => [r.id, r.similarity, r.sim_lesson ?? null]);",
        &entrada,
    );
    let mut recortes = 0;
    for ((filas, estricto, objetivo), e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        let opcion = engram_motor::recall::OpcionAdaptativa {
            estricto: *estricto,
            objetivo_n: *objetivo,
        };
        let propio = aplicar_piso_adaptativo(filas, Some(&opcion));
        let nodo = e.como_lista().unwrap();
        recortes += usize::from(propio.len() < filas.len());
        assert_eq!(
            propio.len(),
            nodo.len(),
            "{filas:?} estricto {estricto} n {objetivo}"
        );
        for (p, x) in propio.iter().zip(nodo) {
            let x = x.como_lista().unwrap();
            assert_eq!(p.id as f64, x[0].como_numero().unwrap());
            assert_eq!(p.sim, x[1].como_numero().unwrap());
            assert_eq!(p.lec, x[2].como_numero());
        }
    }
    assert!(recortes > 1000, "la muestra debe recortar ({recortes})");
    // Sin opción: la entrada tal cual.
    let filas = vec![Fila {
        id: 1,
        sim: 0.1,
        lec: None,
    }];
    assert_eq!(aplicar_piso_adaptativo(&filas, None), filas);
}

#[test]
fn opcion_adaptativa_como_node() {
    // Cada caso: [hay valor, valor, estricto por defecto o null].
    let valores: Vec<Valor> = vec![
        Valor::Booleano(true),
        Valor::Booleano(false),
        Valor::Nulo,
        n(0.0),
        n(3.0),
        t("x"),
        t(""),
        lista([]),
        lista([n(1.0)]),
        obj(vec![]),
        obj(vec![("strict", n(0.5))]),
        obj(vec![("strict", n(1.0)), ("target_n", n(0.0))]),
        obj(vec![("strict", n(0.0))]),
        obj(vec![("strict", n(1.5))]),
        obj(vec![("strict", n(-1.0))]),
        obj(vec![("strict", t("0.5"))]),
        obj(vec![("strict", Valor::Nulo), ("target_n", Valor::Nulo)]),
        obj(vec![("strict", Valor::Booleano(false))]),
        obj(vec![("strict", lista([n(1.0), n(2.0)]))]),
        obj(vec![("strict", obj(vec![]))]),
        obj(vec![("target_n", n(2.5))]),
        obj(vec![("target_n", n(-1.0))]),
        obj(vec![("target_n", t("3"))]),
        obj(vec![("target_n", n(1e300))]),
        obj(vec![("target_n", Valor::Booleano(true))]),
        obj(vec![("target_n", n(-0.0))]),
        obj(vec![
            ("strict", n(0.8)),
            ("target_n", n(4.0)),
            ("otra", n(1.0)),
        ]),
    ];
    let defectos = [None, Some(0.79), Some(5.0), Some(0.0)];
    let mut casos: Vec<(Option<Valor>, Option<f64>)> = Vec::new();
    for v in &valores {
        for d in defectos {
            casos.push((Some(v.clone()), d));
        }
    }
    casos.push((None, None));
    casos.push((None, Some(0.79)));
    let entrada = lista(casos.iter().map(|(v, d)| {
        lista([
            Valor::Booleano(v.is_some()),
            v.clone().unwrap_or(Valor::Nulo),
            d.map_or(Valor::Nulo, n),
        ])
    }));
    let esperado = evaluar_modulo(
        ORACULO,
        "src/adaptive-floor.js",
        "try { const r = m.normalizeAdaptiveOption(caso[0] ? caso[1] : undefined, caso[2] === null ? undefined : caso[2]); return { ok: r }; } catch (e) { return { error: e.name, mensaje: e.message }; }",
        &entrada,
    );
    let (mut aceptados, mut rechazados) = (0, 0);
    for ((v, d), e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        let propio = normalizar_opcion_adaptativa(v.as_ref(), *d);
        match (propio, e.campo("ok"), e.campo("error")) {
            (Ok(None), Some(ok), _) => assert!(ok.es_nulo(), "{v:?} {d:?}"),
            (Ok(Some(o)), Some(ok), _) => {
                aceptados += 1;
                assert_eq!(
                    o.estricto,
                    ok.campo("strict").unwrap().como_numero().unwrap(),
                    "{v:?} {d:?}"
                );
                // `usize` satura donde `slice` de JavaScript también equivale a «todos».
                assert_eq!(
                    o.objetivo_n as f64,
                    ok.campo("target_n")
                        .unwrap()
                        .como_numero()
                        .unwrap()
                        .min(usize::MAX as f64)
                );
            }
            (Err(err), _, Some(nombre)) => {
                rechazados += 1;
                let mensaje = e.campo("mensaje").unwrap().como_texto().unwrap();
                assert_eq!(err.to_string(), mensaje, "{v:?} {d:?}");
                let tipo = match err {
                    ErrorOpcionRecall::Tipo(_) => "TypeError",
                    ErrorOpcionRecall::Rango(_) => "RangeError",
                    ErrorOpcionRecall::Desconocida(_) => "Error",
                };
                assert_eq!(tipo, nombre.como_texto().unwrap(), "{v:?} {d:?}");
            }
            otro => panic!("divergencia para {v:?} {d:?}: {otro:?} frente a {e:?}"),
        }
    }
    assert!(
        aceptados > 15 && rechazados > 30,
        "{aceptados}/{rechazados}"
    );
}

// ───────────────────────── profundidad automática ─────────────────────────

/// Texto de un doble tal como lo da `String(x)` en el guion de Node.
fn texto_de(v: &Valor) -> String {
    v.como_texto().unwrap().to_string()
}

#[test]
fn config_de_profundidad_como_node() {
    let mut az = Azar::new(0x5EED_0605);
    let entornos: &[Option<&str>] = &[
        None,
        Some(""),
        Some("1"),
        Some("true"),
        Some("0"),
        Some("TRUE"),
        Some("0.7"),
        Some("abc"),
        Some("12"),
        Some("12abc"),
        Some("  5"),
        Some("-3"),
        Some("0.9x"),
        Some("1e2"),
    ];
    struct Caso {
        opciones: OpcionesProfundidad,
        persistido: EstadoPersistido,
        env: [Option<&'static str>; 5],
    }
    let finito = |az: &mut Azar| -> Option<f64> {
        match az.hasta(5) {
            0 | 1 => None,
            _ => Some([0.3, 0.7, 0.0, -1.0, 100.0][az.hasta(5)]),
        }
    };
    let casos: Vec<Caso> = (0..6000)
        .map(|_| Caso {
            opciones: OpcionesProfundidad {
                activa: [None, Some(true), Some(false)][az.hasta(3)],
                sim: finito(&mut az),
                pool: [
                    None,
                    Some(50.0),
                    Some(0.0),
                    Some(-1.0),
                    Some(2.5),
                    Some(100.0),
                ][az.hasta(6)],
                alfa: finito(&mut az),
                relax: finito(&mut az),
            },
            persistido: EstadoPersistido {
                alfa: finito(&mut az),
                relax: finito(&mut az),
            },
            env: [
                *az.elegir(entornos),
                *az.elegir(entornos),
                *az.elegir(entornos),
                *az.elegir(entornos),
                *az.elegir(entornos),
            ],
        })
        .collect();
    const CLAVES: [&str; 5] = [
        "ENGRAM_AUTO_DEPTH",
        "ENGRAM_AUTO_DEPTH_SIM",
        "ENGRAM_AUTO_DEPTH_POOL",
        "ENGRAM_AUTO_DEPTH_ALPHA",
        "ENGRAM_AUTO_DEPTH_RELAX",
    ];
    let entrada = lista(casos.iter().map(|c| {
        let mut env = Objeto::new();
        for (clave, v) in CLAVES.iter().zip(c.env) {
            if let Some(v) = v {
                env.insertar(*clave, t(v));
            }
        }
        let mut opts = Objeto::new();
        if let Some(a) = c.opciones.activa {
            opts.insertar("auto_depth", Valor::Booleano(a));
        }
        for (k, v) in [
            ("auto_depth_sim", c.opciones.sim),
            ("auto_depth_pool", c.opciones.pool),
            ("auto_depth_alpha", c.opciones.alfa),
            ("auto_depth_relax", c.opciones.relax),
        ] {
            if let Some(v) = v {
                opts.insertar(k, n(v));
            }
        }
        let mut per = Objeto::new();
        for (k, v) in [("alpha", c.persistido.alfa), ("relax", c.persistido.relax)] {
            if let Some(v) = v {
                per.insertar(k, n(v));
            }
        }
        lista([Valor::Objeto(opts), Valor::Objeto(env), Valor::Objeto(per)])
    }));
    let esperado = evaluar_modulo(
        ORACULO,
        "src/auto-depth.js",
        "const r = m.resolveAutoDepthConfig(caso[0], caso[1], caso[2]); return { on: r.on, sim: String(r.sim), pool: String(r.pool), alpha: String(r.alpha), relax: String(r.relax) };",
        &entrada,
    );
    let mut con_nan = 0;
    let mut no_comparables = 0;
    for (c, e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        // D-731: el entorno de Node con el texto de mismo efecto en Rust; sin equivalente (un
        // `NaN` que Node arrastraba) el caso no se compara.
        let pares: Option<Vec<(String, String)>> = CLAVES
            .iter()
            .zip(c.env)
            .filter_map(|(k, v)| v.map(|v| (*k, v)))
            .map(|(k, v)| match traducir(k, v) {
                Traduccion::Texto(t) => Some((k.to_string(), t)),
                Traduccion::NoComparable => None,
            })
            .collect();
        let Some(pares) = pares else {
            no_comparables += 1;
            continue;
        };
        let config = Config::desde_pares(pares);
        let r = resolver_config_profundidad(&c.opciones, &config, &c.persistido);
        assert_eq!(
            r.activa,
            e.campo("on").unwrap().como_booleano().unwrap(),
            "on"
        );
        for (campo, propio) in [
            ("sim", r.sim),
            ("pool", r.pool),
            ("alpha", r.alfa),
            ("relax", r.relax),
        ] {
            let esperado = texto_de(e.campo(campo).unwrap());
            let propio = engram_motor::json::numero_a_texto(propio);
            assert_eq!(propio, esperado, "{campo} de {:?} {:?}", c.opciones, c.env);
            con_nan += usize::from(esperado == "NaN");
        }
    }
    // La basura del entorno que Node arrastraba como `NaN` ya no se compara (D-731): la muestra
    // debe seguir llevándola para que el salto quede ejercido.
    assert!(
        no_comparables + con_nan > 100,
        "la muestra debe llevar basura de entorno ({no_comparables} sin equivalente, {con_nan} NaN)"
    );
}

#[test]
fn decision_de_profundidad_como_node() {
    let mut az = Azar::new(0x5EED_0606);
    let casos: Vec<(Vec<Fila>, f64, bool, bool)> = (0..6000)
        .map(|_| {
            (
                filas_al_azar(&mut az),
                [0.4, 0.6, 0.9, 1.0][az.hasta(4)],
                az.chance(70),
                az.chance(30),
            )
        })
        .collect();
    let entrada = lista(casos.iter().map(|(f, s, on, ad)| {
        lista([
            lista(f.iter().map(fila_a_valor)),
            n(*s),
            Valor::Booleano(*on),
            Valor::Booleano(*ad),
        ])
    }));
    let esperado = evaluar_modulo(
        ORACULO,
        "src/auto-depth.js",
        "return m.decideAutoDepth(caso[0], { on: caso[2], sim: caso[1] }, caso[3]);",
        &entrada,
    );
    let mut disparos = 0;
    for ((f, sim, on, ad), e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        let cfg = ConfigProfundidad {
            activa: *on,
            sim: *sim,
            pool: 100.0,
            alfa: 0.85,
            relax: 0.5,
        };
        let d = decidir_profundidad_auto(f, &cfg, *ad);
        assert_eq!(
            d.disparada,
            e.campo("fired").unwrap().como_booleano().unwrap(),
            "{f:?} {sim} {on} {ad}"
        );
        assert_eq!(d.techo, e.campo("ceilSim").unwrap().como_numero().unwrap());
        disparos += usize::from(d.disparada);
    }
    assert!(disparos > 500, "la muestra debe disparar ({disparos})");
}

// ───────────────────────── dial de esfuerzo ─────────────────────────

fn mandos_a_valor(m: &MandosRecall) -> Valor {
    let mut o = Objeto::new();
    if let Some(v) = m.top_k {
        o.insertar("top_k", n(v as f64));
    }
    if let Some(v) = m.threshold {
        o.insertar("threshold", n(v));
    }
    if let Some(v) = m.full_limit {
        o.insertar("full_limit", n(v as f64));
    }
    for (k, v) in [
        ("expand_entities", m.expand_entities),
        ("expand_semantic", m.expand_semantic),
        ("rerank", m.rerank),
    ] {
        if let Some(v) = v {
            o.insertar(k, Valor::Booleano(v));
        }
    }
    if let Some(v) = &m.adaptive {
        o.insertar("adaptive", v.clone());
    }
    Valor::Objeto(o)
}

fn mandos_al_azar(az: &mut Azar) -> MandosRecall {
    MandosRecall {
        top_k: az.chance(40).then(|| 1 + az.hasta(30) as u32),
        threshold: az.chance(40).then(|| az.hasta(100) as f64 / 100.0),
        full_limit: az.chance(40).then(|| az.hasta(6) as u32),
        expand_entities: az.chance(40).then(|| az.chance(50)),
        expand_semantic: az.chance(40).then(|| az.chance(50)),
        rerank: az.chance(40).then(|| az.chance(50)),
        adaptive: az.chance(40).then(|| {
            if az.chance(50) {
                Valor::Booleano(true)
            } else {
                obj(vec![("strict", n(0.8)), ("target_n", n(2.0))])
            }
        }),
    }
}

#[test]
fn esfuerzo_como_node() {
    let mut az = Azar::new(0x5EED_0607);
    let niveles: [Option<&str>; 8] = [
        Some("low"),
        Some("medium"),
        Some("high"),
        Some("max"),
        None,
        Some("LOW"),
        Some(""),
        Some("extra"),
    ];
    let casos: Vec<(Option<&str>, MandosRecall)> = (0..3000)
        .map(|_| (*az.elegir(&niveles), mandos_al_azar(&mut az)))
        .collect();
    let entrada = lista(
        casos
            .iter()
            .map(|(nv, m)| lista([nv.map_or(Valor::Nulo, t), mandos_a_valor(m)])),
    );
    let esperado = evaluar_modulo(
        ORACULO,
        "src/effort.js",
        "try { return { ok: m.resolveEffort(caso[0] === null ? undefined : caso[0], caso[1]) }; } catch (e) { return { error: e.message }; }",
        &entrada,
    );
    let tabla = presets_predeterminados();
    let (mut ok, mut err) = (0, 0);
    for ((nv, m), e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        let nivel = nv.map(t);
        let args = mandos_a_valor(m);
        match (
            resolver_esfuerzo(nivel.as_ref(), args.como_objeto().unwrap(), &tabla),
            e.campo("ok"),
            e.campo("error"),
        ) {
            (Ok(r), Some(nodo), _) => {
                ok += 1;
                assert_eq!(canon(&Valor::Objeto(r)), canon(nodo), "{nv:?} {m:?}");
            }
            (Err(r), _, Some(msg)) => {
                err += 1;
                assert_eq!(r.to_string(), msg.como_texto().unwrap());
            }
            otro => panic!("divergencia para {nv:?} {m:?}: {otro:?}"),
        }
    }
    assert!(ok > 1500 && err > 800, "{ok}/{err}");
}

#[test]
fn presets_como_node() {
    // Los presets por defecto y los orgánicos para umbrales al azar.
    let mut az = Azar::new(0x5EED_0608);
    let umbrales: Vec<Umbrales> = (0..200)
        .map(|_| {
            let a1 = resumen_al_azar(&mut az);
            let a2 = resumen_al_azar(&mut az);
            derivar_umbrales(&a1, &a2, None, None)
        })
        .collect();
    let entrada = lista(umbrales.iter().map(|u| {
        obj(campos_umbrales(u)
            .iter()
            .map(|(k, v)| (*k, n(*v)))
            .collect())
    }));
    let esperado = evaluar_modulo(
        ORACULO,
        "src/effort.js",
        "return { defecto: m.EFFORT_PRESETS, organicos: m.organicEffortPresets(caso) };",
        &entrada,
    );
    let por_defecto = presets_predeterminados();
    for (u, e) in umbrales.iter().zip(esperado.como_lista().unwrap()) {
        let nodo_def = e.campo("defecto").unwrap();
        let nodo_org = e.campo("organicos").unwrap();
        let organicos = presets_organicos(u);
        for (nivel, d, o) in [
            ("low", &por_defecto.bajo, &organicos.bajo),
            ("medium", &por_defecto.medio, &organicos.medio),
            ("high", &por_defecto.alto, &organicos.alto),
            ("max", &por_defecto.maximo, &organicos.maximo),
        ] {
            assert_eq!(
                canon(&mandos_a_valor(d)),
                canon(nodo_def.campo(nivel).unwrap()),
                "{nivel}"
            );
            assert_eq!(
                canon(&mandos_a_valor(o)),
                canon(nodo_org.campo(nivel).unwrap()),
                "{nivel} orgánico {u:?}"
            );
        }
    }
}

// ───────────────────────── regulador de la profundidad ─────────────────────────

#[test]
fn regulador_de_profundidad_como_node() {
    use engram_motor::recall::{decidir_alfa, MotivoRegulador, ParametrosRegulador};
    let mut az = Azar::new(0x5EED_0609);
    type Caso = (f64, Option<f64>, f64, [Option<f64>; 6]);
    let casos: Vec<Caso> = (0..6000)
        .map(|_| {
            let sobre = |az: &mut Azar, v: f64| az.chance(25).then_some(v);
            (
                // Alfa actual: dentro, en los extremos y fuera de rango.
                [
                    0.0, 0.05, 0.1, 0.1004, 0.25, 0.5, 0.85, 0.95, 1.0, 1.2, -1.0,
                ][az.hasta(11)],
                // Muestra: justo en el límite, por debajo, por encima y no finita (null).
                [
                    Some(0.0),
                    Some(19.0),
                    Some(20.0),
                    Some(21.0),
                    Some(100.0),
                    None,
                ][az.hasta(6)],
                [0.0, 0.1, 0.15, 0.16, 0.3, 0.44, 0.45, 0.46, 1.0][az.hasta(9)],
                [
                    sobre(&mut az, 5.0),
                    sobre(&mut az, 0.05),
                    sobre(&mut az, 0.2),
                    sobre(&mut az, 0.9),
                    sobre(&mut az, 0.2),
                    sobre(&mut az, 0.5),
                ],
            )
        })
        .collect();
    let entrada = lista(casos.iter().map(|(alfa, nev, tasa, o)| {
        let mut opts = Objeto::new();
        for (k, v) in [
            ("minSample", o[0]),
            ("step", o[1]),
            ("alphaMin", o[2]),
            ("alphaMax", o[3]),
            ("targetLow", o[4]),
            ("targetHigh", o[5]),
        ] {
            if let Some(v) = v {
                opts.insertar(k, n(v));
            }
        }
        lista([
            n(*alfa),
            nev.map_or(Valor::Nulo, n),
            n(*tasa),
            Valor::Objeto(opts),
        ])
    }));
    let esperado = evaluar_modulo(
        ORACULO,
        "src/auto-depth-tuner.js",
        "const r = m.decideAlpha({ alpha: caso[0], nEval: caso[1] === null ? NaN : caso[1], usefulRate: caso[2] }, caso[3]); return { alpha: String(r.alpha), moved: r.moved, reason: r.reason };",
        &entrada,
    );
    let mut movidos = 0;
    let mut motivos = std::collections::BTreeSet::new();
    for ((alfa, nev, tasa, o), e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        let d = ParametrosRegulador::default();
        let p = ParametrosRegulador {
            muestra_minima: o[0].unwrap_or(d.muestra_minima),
            paso: o[1].unwrap_or(d.paso),
            alfa_min: o[2].unwrap_or(d.alfa_min),
            alfa_max: o[3].unwrap_or(d.alfa_max),
            objetivo_bajo: o[4].unwrap_or(d.objetivo_bajo),
            objetivo_alto: o[5].unwrap_or(d.objetivo_alto),
        };
        let r = decidir_alfa(*alfa, nev.unwrap_or(f64::NAN), *tasa, &p);
        assert_eq!(
            engram_motor::json::numero_a_texto(r.alfa),
            texto_de(e.campo("alpha").unwrap()),
            "alfa {alfa} nEval {nev:?} tasa {tasa} {o:?}"
        );
        assert_eq!(
            r.movido,
            e.campo("moved").unwrap().como_booleano().unwrap(),
            "{alfa} {nev:?} {tasa}"
        );
        let nombre = match r.motivo {
            MotivoRegulador::MuestraInsuficiente => "insufficient-sample",
            MotivoRegulador::RelajarPorUtilidad => "useful-relax",
            MotivoRegulador::EndurecerPorRuido => "noise-tighten",
            MotivoRegulador::Estable => "stable",
            MotivoRegulador::EnElSuelo => "at-floor",
            MotivoRegulador::EnElTecho => "at-ceiling",
        };
        assert_eq!(
            nombre,
            e.campo("reason").unwrap().como_texto().unwrap(),
            "{alfa} {nev:?} {tasa} {o:?}"
        );
        movidos += usize::from(r.movido);
        motivos.insert(nombre);
    }
    assert!(movidos > 1000, "la muestra debe mover el dial ({movidos})");
    assert_eq!(
        motivos.len(),
        6,
        "deben aparecer los seis motivos: {motivos:?}"
    );
}
