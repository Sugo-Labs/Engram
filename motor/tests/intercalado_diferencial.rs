//! Prueba DIFERENCIAL de `recall::{intercalado, juez}` contra `src/interleave.js` de Node
//! (importado en solo lectura): semilla FNV, intercalado team-draft, atribución, probabilidad
//! posterior, decisión del experimento y recuento de victorias desde un registro de eventos.
//!
//! Oráculo CONGELADO: `tests/datos/intercalado_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Ya no lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369):
//! se edita a propósito revisando el diff. Plataforma: independiente.

mod comun;

const ORACULO: &str = "intercalado_diferencial_node.json";

use comun::congelado::evaluar_modulo;
use comun::Azar;
use engram_motor::json::{Objeto, Valor};
use engram_motor::recall::{
    atribuir_victoria_de_consulta, contar_victorias, decidir_experimento, es_resultado_primario,
    intercalar_team_draft, probabilidad_posterior_de_b, semilla_de, ConId, Equipo, Experimento,
    ParametrosDelJuez, TipoDeExperimento, Veredicto,
};
use std::collections::BTreeMap;

const MODULO: &str = "src/interleave.js";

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

#[derive(Clone, Debug, PartialEq)]
struct R(i64);
impl ConId for R {
    fn id(&self) -> i64 {
        self.0
    }
}

fn equipo_a_texto(e: Equipo) -> &'static str {
    match e {
        Equipo::A => "A",
        Equipo::B => "B",
    }
}

#[test]
fn semilla_y_primarios_como_node() {
    let mut az = Azar::new(0x5EED_0701);
    const P: &[&str] = &[
        "a", "Miura", "ñu", "😀", " ", "recall", "é", "\u{FEFF}", "1", "-",
    ];
    let mut casos: Vec<String> = (0..4000)
        .map(|_| {
            let k = az.hasta(8);
            (0..k).map(|_| *az.elegir(P)).collect()
        })
        .collect();
    casos.push(String::new());
    let r = evaluar_modulo(
        ORACULO,
        MODULO,
        "return m.hashSeed(caso);",
        &lista(casos.iter().map(|c| t(c))),
    );
    for (c, e) in casos.iter().zip(r.como_lista().unwrap()) {
        assert_eq!(
            f64::from(semilla_de(c)),
            e.como_numero().unwrap(),
            "hashSeed({c:?})"
        );
    }
    let etiquetas = [
        None,
        Some("rrf"),
        Some("entity_expansion"),
        Some("semantic_expansion"),
        Some("x"),
    ];
    let r = evaluar_modulo(
        ORACULO,
        MODULO,
        "return m.isPrimaryMatch(caso === null ? {} : { reached_by: caso });",
        &lista(etiquetas.iter().map(|e| e.map_or(Valor::Nulo, t))),
    );
    for (e, x) in etiquetas.iter().zip(r.como_lista().unwrap()) {
        assert_eq!(
            es_resultado_primario(*e),
            x.como_booleano().unwrap(),
            "{e:?}"
        );
    }
}

#[test]
fn team_draft_como_node() {
    let mut az = Azar::new(0x5EED_0702);
    type Caso = (Vec<i64>, Vec<i64>, usize, u32);
    let casos: Vec<Caso> = (0..6000)
        .map(|_| {
            let ids = |az: &mut Azar| -> Vec<i64> {
                let k = az.hasta(10);
                // Ids de un pool pequeño para forzar duplicados entre listas (y dentro de una).
                (0..k).map(|_| 1 + az.hasta(12) as i64).collect()
            };
            (
                ids(&mut az),
                ids(&mut az),
                az.hasta(14),
                az.siguiente() as u32,
            )
        })
        .collect();
    let entrada = lista(casos.iter().map(|(a, b, k, s)| {
        lista([
            lista(a.iter().map(|i| obj(vec![("id", n(*i as f64))]))),
            lista(b.iter().map(|i| obj(vec![("id", n(*i as f64))]))),
            n(*k as f64),
            n(f64::from(*s)),
        ])
    }));
    let esperado = evaluar_modulo(
        ORACULO,
        MODULO,
        "const r = m.teamDraftInterleave(caso[0], caso[1], caso[2], caso[3]); return { ids: r.items.map(x => x.id), teams: r.teams };",
        &entrada,
    );
    let mut con_duplicados = 0;
    for ((a, b, k, s), e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        let la: Vec<R> = a.iter().map(|i| R(*i)).collect();
        let lb: Vec<R> = b.iter().map(|i| R(*i)).collect();
        let r = intercalar_team_draft(&la, &lb, *k, *s);
        let ids: Vec<f64> = r.elementos.iter().map(|x| x.0 as f64).collect();
        let nodo_ids: Vec<f64> = e
            .campo("ids")
            .unwrap()
            .como_lista()
            .unwrap()
            .iter()
            .map(|x| x.como_numero().unwrap())
            .collect();
        assert_eq!(ids, nodo_ids, "{a:?} {b:?} k={k} semilla={s}");
        let nodo_equipos: BTreeMap<String, String> = e
            .campo("teams")
            .unwrap()
            .como_objeto()
            .unwrap()
            .iter()
            .map(|(c, v)| (c.to_string(), v.como_texto().unwrap().to_string()))
            .collect();
        let propios: BTreeMap<String, String> = r
            .equipos
            .iter()
            .map(|(c, v)| (c.clone(), equipo_a_texto(*v).to_string()))
            .collect();
        assert_eq!(propios, nodo_equipos);
        con_duplicados += usize::from(a.iter().any(|i| b.contains(i)));
    }
    assert!(
        con_duplicados > 3000,
        "la muestra debe solapar listas ({con_duplicados})"
    );
}

#[test]
fn atribucion_de_consulta_como_node() {
    let mut az = Azar::new(0x5EED_0703);
    let casos: Vec<(BTreeMap<String, Equipo>, Vec<i64>)> = (0..4000)
        .map(|_| {
            let mut equipos = BTreeMap::new();
            for id in 1..=8 {
                if az.chance(70) {
                    equipos.insert(
                        id.to_string(),
                        if az.chance(50) { Equipo::A } else { Equipo::B },
                    );
                }
            }
            let k = az.hasta(7);
            (equipos, (0..k).map(|_| 1 + az.hasta(9) as i64).collect())
        })
        .collect();
    let entrada = lista(casos.iter().map(|(e, u)| {
        lista([
            obj(e
                .iter()
                .map(|(k, v)| (k.as_str(), t(equipo_a_texto(*v))))
                .collect()),
            lista(u.iter().map(|i| n(*i as f64))),
        ])
    }));
    let esperado = evaluar_modulo(
        ORACULO,
        MODULO,
        "return m.attributeQueryWin(caso[0], caso[1]);",
        &entrada,
    );
    let mut con_ganador = 0;
    for ((e, u), x) in casos.iter().zip(esperado.como_lista().unwrap()) {
        let usados: Vec<String> = u.iter().map(i64::to_string).collect();
        let propio = atribuir_victoria_de_consulta(e, &usados).map(equipo_a_texto);
        assert_eq!(propio, x.como_texto(), "{e:?} {u:?}");
        con_ganador += usize::from(propio.is_some());
    }
    assert!(
        con_ganador > 1500,
        "la muestra debe tener ganadores ({con_ganador})"
    );
}

/// Diferencia relativa máxima admitida en la probabilidad posterior: las funciones matemáticas de
/// la plataforma pueden diferir en el último bit de V8 (ver la cabecera de `juez`).
const TOLERANCIA: f64 = 1e-10;

#[test]
fn probabilidad_posterior_como_node() {
    let mut az = Azar::new(0x5EED_0704);
    let mut pares: Vec<(u64, u64)> = (0..3000)
        .map(|_| (az.hasta(400) as u64, az.hasta(400) as u64))
        .collect();
    pares.extend([
        (0, 0),
        (0, 1),
        (1, 0),
        (100, 100),
        (3, 120),
        (1000, 1000),
        (5000, 4900),
    ]);
    let esperado = evaluar_modulo(
        ORACULO,
        MODULO,
        "return m.posteriorBWins(caso[0], caso[1]);",
        &lista(
            pares
                .iter()
                .map(|(a, b)| lista([n(*a as f64), n(*b as f64)])),
        ),
    );
    let (mut exactos, mut peor) = (0usize, 0.0_f64);
    for ((a, b), e) in pares.iter().zip(esperado.como_lista().unwrap()) {
        let propio = probabilidad_posterior_de_b(*a, *b);
        let nodo = e.como_numero().unwrap();
        if propio == nodo {
            exactos += 1;
        }
        let rel = if nodo == 0.0 {
            propio.abs()
        } else {
            ((propio - nodo) / nodo).abs()
        };
        peor = peor.max(rel);
        assert!(
            rel <= TOLERANCIA,
            "posterior({a}, {b}): {propio} frente a {nodo}"
        );
    }
    eprintln!(
        "posterior: {exactos}/{} idénticas al bit; peor diferencia relativa {peor:e}",
        pares.len()
    );
}

#[test]
fn decision_del_experimento_como_node() {
    let mut az = Azar::new(0x5EED_0705);
    type Caso = (u64, u64, f64, f64, f64, bool);
    let casos: Vec<Caso> = (0..6000)
        .map(|_| {
            (
                az.hasta(150) as u64,
                az.hasta(150) as u64,
                *az.elegir(&[0.5, 0.9, 0.95, 0.99]),
                *az.elegir(&[10.0, 50.0, 100.0]),
                *az.elegir(&[100.0, 200.0, 1000.0]),
                az.chance(50),
            )
        })
        .collect();
    let entrada = lista(casos.iter().map(|(a, b, p, nmin, nmax, aa)| {
        lista([
            n(*a as f64),
            n(*b as f64),
            n(*p),
            n(*nmin),
            n(*nmax),
            t(if *aa { "aa" } else { "ab" }),
        ])
    }));
    let esperado = evaluar_modulo(
        ORACULO,
        MODULO,
        "return m.decideExperiment({ winsA: caso[0], winsB: caso[1], pMin: caso[2], nMin: caso[3], nMax: caso[4], kind: caso[5] });",
        &entrada,
    );
    let mut vistos: BTreeMap<&str, usize> = BTreeMap::new();
    for ((a, b, p, nmin, nmax, aa), e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        let parametros = ParametrosDelJuez {
            p_min: *p,
            n_min: *nmin,
            n_max: *nmax,
            tipo: if *aa {
                TipoDeExperimento::Aa
            } else {
                TipoDeExperimento::Ab
            },
        };
        let d = decidir_experimento(*a, *b, &parametros);
        let nombre = match d.veredicto {
            Veredicto::EnCurso => "running",
            Veredicto::PromueveA => "promote_a",
            Veredicto::PromueveB => "promote_b",
            Veredicto::NoSepara => "no_separa",
            Veredicto::AaCorrecto => "aa_ok",
            Veredicto::AaFallido => "aa_fail",
        };
        assert_eq!(
            nombre,
            e.campo("verdict").unwrap().como_texto().unwrap(),
            "{a} {b} {p} {nmin} {nmax} {aa}"
        );
        assert_eq!(d.n as f64, e.campo("n").unwrap().como_numero().unwrap());
        let nodo_p = e.campo("pB").unwrap().como_numero().unwrap();
        assert!(((d.p_b - nodo_p) / nodo_p).abs() <= TOLERANCIA);
        *vistos.entry(nombre).or_insert(0) += 1;
    }
    for v in [
        "running",
        "promote_a",
        "promote_b",
        "no_separa",
        "aa_ok",
        "aa_fail",
    ] {
        assert!(
            vistos.get(v).copied().unwrap_or(0) > 20,
            "veredicto {v} poco cubierto: {vistos:?}"
        );
    }
    // Parámetros por defecto del juez.
    let d = ParametrosDelJuez::default();
    assert_eq!(
        (d.p_min, d.n_min, d.n_max, d.tipo),
        (0.95, 100.0, 1000.0, TipoDeExperimento::Ab)
    );
}

fn evento_al_azar(az: &mut Azar) -> Valor {
    let mut o = Objeto::new();
    if az.chance(90) {
        // Instantes antes y después de la creación del experimento (2026-06-01T00:00:00Z).
        let ts = [
            "2026-05-31T23:59:59.999Z",
            "2026-06-01T00:00:00.000Z",
            "2026-06-01T10:00:00.000Z",
            "2026-07-01T00:00:00Z",
            "no es una fecha",
        ];
        o.insertar("ts", t(az.elegir(&ts)));
    }
    let pids = [Some(n(1.0)), Some(n(2.0)), Some(t("a")), None];
    if let Some(p) = az.elegir(&pids) {
        o.insertar("pid", p.clone());
    }
    match az.hasta(5) {
        0 | 1 => {
            o.insertar("source", t("manual_recall"));
            let mut teams = Objeto::new();
            for id in 1..=6 {
                if az.chance(70) {
                    teams.insertar(id.to_string(), t(if az.chance(50) { "A" } else { "B" }));
                }
            }
            let mut exp = Objeto::new();
            exp.insertar("exp_id", n(*az.elegir(&[7.0, 7.0, 8.0])));
            if az.chance(90) {
                exp.insertar("teams", Valor::Objeto(teams));
            }
            o.insertar("exp", Valor::Objeto(exp));
        }
        2 | 3 => {
            o.insertar("source", t("mark_useful"));
            if az.chance(90) {
                let k = az.hasta(5);
                let marcas = (0..k).map(|_| {
                    let mut m = Objeto::new();
                    if az.chance(90) {
                        m.insertar("id", n(1.0 + az.hasta(7) as f64));
                    }
                    match az.hasta(6) {
                        0 => m.insertar("value", n(-1.0)),
                        1 => m.insertar("value", Valor::Nulo),
                        2 => m.insertar("value", t("1")),
                        3 => {}
                        _ => m.insertar("value", n(1.0)),
                    }
                    Valor::Objeto(m)
                });
                o.insertar("marks", lista(marcas));
            }
        }
        _ => o.insertar("source", t("otro")),
    }
    Valor::Objeto(o)
}

#[test]
fn victorias_desde_el_registro_como_node() {
    let mut az = Azar::new(0x5EED_0706);
    let casos: Vec<Vec<Valor>> = (0..2500)
        .map(|_| {
            let k = az.hasta(14);
            (0..k).map(|_| evento_al_azar(&mut az)).collect()
        })
        .collect();
    let creado = 1_780_272_000_000.0; // 2026-06-01T00:00:00Z
    let entrada = lista(casos.iter().map(|ev| lista(ev.iter().cloned())));
    let esperado = evaluar_modulo(
        ORACULO,
        MODULO,
        "return m.computeExperimentWins(caso, { id: 7, created_at: 1780272000000 });",
        &entrada,
    );
    let (mut con_victorias, mut con_consultas) = (0, 0);
    for (ev, e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        let v = contar_victorias(
            ev,
            &Experimento {
                id: 7.0,
                creado_en: creado,
            },
        );
        assert_eq!(
            v.a as f64,
            e.campo("winsA").unwrap().como_numero().unwrap(),
            "{ev:?}"
        );
        assert_eq!(
            v.b as f64,
            e.campo("winsB").unwrap().como_numero().unwrap(),
            "{ev:?}"
        );
        assert_eq!(
            v.consultas as f64,
            e.campo("queries").unwrap().como_numero().unwrap()
        );
        con_victorias += usize::from(v.a + v.b > 0);
        con_consultas += usize::from(v.consultas > 0);
    }
    assert!(
        con_victorias > 150,
        "la muestra debe acreditar victorias ({con_victorias})"
    );
    assert!(con_consultas > 1500);
}
