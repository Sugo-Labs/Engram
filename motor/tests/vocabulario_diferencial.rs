#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de `vocabulario` contra `src/topic-boost.js`, `src/topics.js` y
//! `src/project-scope.js` de Node (importados en solo lectura). Cada función recibe casos fijos
//! de esquina y miles al azar con semilla fija.
//!
//! Oráculo CONGELADO: `tests/datos/vocabulario_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Ya no lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369):
//! se edita a propósito revisando el diff. Plataforma: independiente.

mod comun;

const ORACULO: &str = "vocabulario_diferencial_node.json";

use comun::congelado::evaluar_modulo;
use comun::Azar;
use engram_motor::json::{Objeto, Valor};
use engram_motor::vocabulario::{
    clave_de_ambito, clave_de_casado, coeficiente_dice, detectar_clusters_de_topics,
    detectar_topics_activos, normalizar_texto, normalizar_topic, resolver_ajuste_de_topic,
    temas_relacionados, tokenizar, AjusteDeTopic, ConteoDeTopic, OpcionesBoost,
};
use std::collections::HashSet;

const TOPIC_BOOST: &str = "src/topic-boost.js";
const TOPICS: &str = "src/topics.js";
const PROJECT_SCOPE: &str = "src/project-scope.js";

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}
fn n(x: f64) -> Valor {
    Valor::Numero(x)
}
fn lista<I: IntoIterator<Item = Valor>>(v: I) -> Valor {
    Valor::Lista(v.into_iter().collect())
}
fn opt(s: Option<&str>) -> Valor {
    s.map_or(Valor::Nulo, t)
}

/// Textos con mayúsculas, tildes, eñes, espacios exóticos, guiones, dígitos, emojis y marcas.
fn textos_al_azar(az: &mut Azar, cuantos: usize) -> Vec<String> {
    const P: &[&str] = &[
        "Miura",
        "recall",
        "SUGO",
        "IA",
        "Arquitectura",
        "agentes",
        "Camión",
        "ÑANDÚ",
        "pingüino",
        "para",
        "como",
        "sobre",
        "luego",
        "mucho",
        "cosa",
        "x",
        "ab",
        "123",
        "9a",
        " ",
        "  ",
        "\t",
        "\n",
        "\u{A0}",
        "\u{FEFF}",
        "-",
        "_",
        "--",
        ".",
        ",",
        "é",
        "e\u{301}",
        "ñ",
        "n\u{303}",
        "😀",
        "\u{1F600}x",
        "Å",
        "\u{212B}",
        "한",
        "İ",
        "ΣΑΣ",
        "ǅ",
        "ß",
    ];
    (0..cuantos)
        .map(|_| {
            let k = az.hasta(7);
            (0..k).map(|_| *az.elegir(P)).collect::<String>()
        })
        .collect()
}

fn como_textos(v: &Valor) -> Vec<String> {
    v.como_lista()
        .unwrap()
        .iter()
        .map(|x| x.como_texto().unwrap().to_string())
        .collect()
}

#[test]
fn claves_de_casado_como_node() {
    let mut az = Azar::new(0x5EED_0401);
    let mut casos = textos_al_azar(&mut az, 4000);
    casos.extend(
        [
            "",
            " ",
            "SUGO-IA",
            "  Sugo   IA  ",
            "Ñu",
            "e\u{301}\u{323}",
            "\u{FEFF}x\u{FEFF}",
        ]
        .map(String::from),
    );
    let entrada = lista(casos.iter().map(|c| t(c)));
    let texto = evaluar_modulo(
        ORACULO,
        TOPIC_BOOST,
        "return m.normalizeText(caso);",
        &entrada,
    );
    let clave = evaluar_modulo(
        ORACULO,
        TOPIC_BOOST,
        "return m.normalizeMatchKey(caso);",
        &entrada,
    );
    let ambito = evaluar_modulo(
        ORACULO,
        PROJECT_SCOPE,
        "return m.normalizeScopeKey(caso);",
        &entrada,
    );
    for (i, c) in casos.iter().enumerate() {
        assert_eq!(
            normalizar_texto(c),
            texto.como_lista().unwrap()[i].como_texto().unwrap(),
            "normalizeText {c:?}"
        );
        assert_eq!(
            clave_de_casado(c),
            clave.como_lista().unwrap()[i].como_texto().unwrap(),
            "normalizeMatchKey {c:?}"
        );
        let esperado = ambito.como_lista().unwrap()[i]
            .como_texto()
            .map(String::from);
        assert_eq!(
            clave_de_ambito(Some(c)),
            esperado,
            "normalizeScopeKey {c:?}"
        );
    }
    // Un valor que no es texto colapsa a «sin proyecto».
    let no_texto = evaluar_modulo(
        ORACULO,
        PROJECT_SCOPE,
        "return m.normalizeScopeKey(caso);",
        &lista([Valor::Nulo, n(5.0), Valor::Booleano(true)]),
    );
    assert!(no_texto.como_lista().unwrap().iter().all(Valor::es_nulo));
    assert_eq!(clave_de_ambito(None), None);
}

#[test]
fn tokenizar_como_node() {
    let mut az = Azar::new(0x5EED_0402);
    let mut casos: Vec<(String, usize)> = textos_al_azar(&mut az, 3000)
        .into_iter()
        .map(|s| (s, 1 + az.hasta(6)))
        .collect();
    // Todas las palabras vacías de Node mezcladas con otras, y la esquina de longitud 0.
    let vacias = "para pero porque como cuando donde esto esta estos estas ese esa esos esas aquel aquella desde hasta sobre entre segun tambien aunque cual cuales quien mucho mucha muchos muchas todo toda todos todas algo algun alguna cosa cosas hacer tener poder mejor menos cada otro otra otros otras antes luego realmente";
    casos.push((vacias.to_string(), 4));
    casos.push((vacias.to_string(), 3));
    for s in ["", " ", "a b", " a", "a ", "  a  b  ", "a-a-a", "Ab ab AB"] {
        for l in 0..4 {
            casos.push((s.to_string(), l));
        }
    }
    let entrada = lista(casos.iter().map(|(s, l)| lista([t(s), n(*l as f64)])));
    let r = evaluar_modulo(
        ORACULO,
        TOPIC_BOOST,
        "return [...m.tokenize(caso[0], caso[1])];",
        &entrada,
    );
    for ((s, l), e) in casos.iter().zip(r.como_lista().unwrap()) {
        assert_eq!(tokenizar(s, *l), como_textos(e), "tokenize({s:?}, {l})");
    }
}

#[test]
fn topics_activos_como_node() {
    let mut az = Azar::new(0x5EED_0403);
    const BASE: &[&str] = &[
        "miura",
        "recall",
        "sugo",
        "ia",
        "arquitectura",
        "agentes",
        "plantillas",
        "debugging",
        "refactor",
        "engram",
        "hooks",
        "grafo",
        "ranking",
        "camión",
        "para",
        "x1",
    ];
    let mut casos: Vec<(Vec<String>, String, usize, f64, usize)> = Vec::new();
    for _ in 0..3000 {
        let nt = az.hasta(12);
        let topics: Vec<String> = (0..nt)
            .map(|_| match az.hasta(10) {
                0 => String::new(),
                1 => "Miura-Recall".to_string(),
                _ => {
                    let k = 1 + az.hasta(3);
                    (0..k)
                        .map(|_| *az.elegir(BASE))
                        .collect::<Vec<_>>()
                        .join("-")
                }
            })
            .collect();
        let np = az.hasta(9);
        let prompt = (0..np)
            .map(|_| *az.elegir(BASE))
            .collect::<Vec<_>>()
            .join(" ");
        let razon = *az.elegir(&[0.0, 0.1, 0.25, 0.25, 0.5, 1.0, 0.34]);
        casos.push((topics, prompt, 2 + az.hasta(4), razon, az.hasta(3)));
    }
    casos.push((
        [
            "miura-recall",
            "miura-recall-arquitectura",
            "plantillas-sugo-ia",
        ]
        .map(String::from)
        .to_vec(),
        "afinar el ranking de miura recall".to_string(),
        4,
        0.25,
        1,
    ));
    let entrada = lista(casos.iter().map(|(tp, pr, l, r, mm)| {
        // En Node la lista admite null; se mezcla uno para el caso de topics inválidos.
        let mut items: Vec<Valor> = tp.iter().map(|x| t(x)).collect();
        items.push(Valor::Nulo);
        lista([lista(items), t(pr), n(*l as f64), n(*r), n(*mm as f64)])
    }));
    let r = evaluar_modulo(
        ORACULO,
        TOPIC_BOOST,
        "return m.detectActiveTopics(caso[1], caso[0], { minTokenLen: caso[2], maxDocFreqRatio: caso[3], minMatches: caso[4] });",
        &entrada,
    );
    let mut con_activos = 0;
    for ((tp, pr, l, ra, mm), e) in casos.iter().zip(r.como_lista().unwrap()) {
        let conocidos: Vec<&str> = tp.iter().map(String::as_str).collect();
        let opciones = OpcionesBoost {
            longitud_minima: *l,
            razon_frecuencia_maxima: *ra,
            coincidencias_minimas: *mm,
        };
        let propio = detectar_topics_activos(pr, &conocidos, &opciones);
        let esperado = e.como_lista().unwrap();
        assert_eq!(
            propio.len(),
            esperado.len(),
            "detectActiveTopics({pr:?}, {tp:?}, {l}, {ra}, {mm})"
        );
        if !propio.is_empty() {
            con_activos += 1;
        }
        for (p, x) in propio.iter().zip(esperado) {
            assert_eq!(p.topic, x.campo("topic").unwrap().como_texto().unwrap());
            assert_eq!(p.coincidencias, como_textos(x.campo("matches").unwrap()));
            assert_eq!(
                p.puntuacion,
                x.campo("score").unwrap().como_numero().unwrap()
            );
        }
    }
    assert!(
        con_activos > 500,
        "la muestra debe activar topics ({con_activos})"
    );
}

#[test]
fn normalizar_topic_como_node() {
    let mut az = Azar::new(0x5EED_0404);
    let mut casos = textos_al_azar(&mut az, 4000);
    casos.extend(
        [
            "",
            "-",
            "--a--",
            "  A  -  B ",
            "Arquitectura  Agentes",
            "a\u{A0}b",
            "\u{FEFF}",
        ]
        .map(String::from),
    );
    let mut entrada: Vec<Valor> = casos.iter().map(|c| t(c)).collect();
    entrada.extend([Valor::Nulo, n(0.0), n(12.5), Valor::Booleano(false)]);
    let r = evaluar_modulo(
        ORACULO,
        TOPICS,
        "return m.normalizeTopic(caso);",
        &lista(entrada),
    );
    let esperado = r.como_lista().unwrap();
    for (c, e) in casos.iter().zip(esperado) {
        assert_eq!(
            normalizar_topic(Some(c)),
            e.como_texto().map(String::from),
            "normalizeTopic {c:?}"
        );
    }
    assert_eq!(normalizar_topic(None), None);
    // `String(0)` = «0», `String(12.5)` = «12.5», `String(false)` = «false».
    assert_eq!(esperado[casos.len() + 1].como_texto(), Some("0"));
    assert_eq!(esperado[casos.len() + 2].como_texto(), Some("12.5"));
    assert_eq!(esperado[casos.len() + 3].como_texto(), Some("false"));
}

#[test]
fn ajuste_de_topic_como_node() {
    let mut az = Azar::new(0x5EED_0405);
    const POOL: &[&str] = &["a", "b", "c", "arquitectura", "debug"];
    struct Caso {
        propuesto: Option<String>,
        vecinos: Vec<Option<String>>,
        existentes: Vec<String>,
        quorum: f64,
    }
    let mut casos: Vec<Caso> = Vec::new();
    for _ in 0..6000 {
        let nv = az.hasta(8);
        let vecinos = (0..nv)
            .map(|_| match az.hasta(6) {
                0 => None,
                1 => Some(String::new()),
                _ => Some(az.elegir(POOL).to_string()),
            })
            .collect();
        let propuesto = match az.hasta(5) {
            0 => None,
            1 => Some(String::new()),
            _ => Some(az.elegir(POOL).to_string()),
        };
        let existentes: Vec<String> = POOL
            .iter()
            .filter(|_| az.chance(70))
            .map(|s| s.to_string())
            .collect();
        let quorum = *az.elegir(&[0.0, 0.3, 0.5, 0.6, 1.0]);
        casos.push(Caso {
            propuesto,
            vecinos,
            existentes,
            quorum,
        });
    }
    let entrada = lista(casos.iter().map(|c| {
        let mut o = Objeto::new();
        o.insertar("proposedTopic", opt(c.propuesto.as_deref()));
        o.insertar(
            "neighbors",
            lista(c.vecinos.iter().map(|v| {
                let mut x = Objeto::new();
                x.insertar("topic", opt(v.as_deref()));
                Valor::Objeto(x)
            })),
        );
        o.insertar("existentes", lista(c.existentes.iter().map(|s| t(s))));
        o.insertar("quorum", n(c.quorum));
        Valor::Objeto(o)
    }));
    let r = evaluar_modulo(
        ORACULO,
        TOPICS,
        "return m.resolveTopicSnap({ proposedTopic: caso.proposedTopic === null ? undefined : caso.proposedTopic, neighbors: caso.neighbors, existingTopics: new Set(caso.existentes), quorum: caso.quorum });",
        &entrada,
    );
    let mut ajustes = 0;
    for (c, e) in casos.iter().zip(r.como_lista().unwrap()) {
        let existentes: HashSet<String> = c.existentes.iter().cloned().collect();
        let vecinos: Vec<Option<&str>> = c.vecinos.iter().map(|v| v.as_deref()).collect();
        let propio =
            resolver_ajuste_de_topic(c.propuesto.as_deref(), &vecinos, &existentes, c.quorum);
        let ajusta = e.campo("snapped").unwrap().como_booleano().unwrap();
        match propio {
            AjusteDeTopic::NoAjusta => assert!(!ajusta, "caso {:?} {:?}", c.propuesto, c.vecinos),
            AjusteDeTopic::Ajusta { de, a } => {
                ajustes += 1;
                assert!(ajusta);
                assert_eq!(a, e.campo("to").unwrap().como_texto().unwrap());
                assert_eq!(de.as_deref(), e.campo("from").unwrap().como_texto());
            }
        }
    }
    assert!(ajustes > 200, "la muestra debe ajustar ({ajustes})");
}

#[test]
fn dice_y_relacion_como_node() {
    let mut az = Azar::new(0x5EED_0406);
    const P: &[&str] = &[
        "arqui",
        "tectura",
        "agentes",
        "miura",
        "recall",
        "-",
        "-",
        "ab",
        "a",
        "x",
        "😀",
        "\u{1F600}",
        "ñu",
        "debug",
        "debu",
        "ing",
        "1",
        "é",
    ];
    let mut pares: Vec<(String, String)> = Vec::new();
    for _ in 0..8000 {
        let k = az.hasta(4);
        let a: String = (0..k).map(|_| *az.elegir(P)).collect();
        let b = if az.chance(60) {
            // Variante de `a` (errata, prefijo o inserción) para llegar a umbrales y raíces.
            let mut v: Vec<char> = a.chars().collect();
            match az.hasta(3) {
                0 if !v.is_empty() => {
                    v.remove(az.hasta(v.len()));
                }
                1 => v.push(*az.elegir(&['x', 'e', '-', 'a'])),
                _ => v.reverse(),
            }
            v.into_iter().collect()
        } else {
            let m = az.hasta(4);
            (0..m).map(|_| *az.elegir(P)).collect()
        };
        pares.push((a, b));
    }
    pares.extend([
        ("".to_string(), "".to_string()),
        ("a".to_string(), "a".to_string()),
    ]);
    let entrada = lista(pares.iter().map(|(a, b)| lista([t(a), t(b)])));
    let dice = evaluar_modulo(
        ORACULO,
        TOPICS,
        "return m.diceCoefficient(caso[0], caso[1]);",
        &entrada,
    );
    let rel = evaluar_modulo(
        ORACULO,
        TOPICS,
        "return m.topicsRelated(caso[0], caso[1]);",
        &entrada,
    );
    let mut relacionados = 0;
    for (i, (a, b)) in pares.iter().enumerate() {
        assert_eq!(
            coeficiente_dice(a, b),
            dice.como_lista().unwrap()[i].como_numero().unwrap(),
            "dice({a:?}, {b:?})"
        );
        let r = rel.como_lista().unwrap()[i].como_booleano().unwrap();
        assert_eq!(temas_relacionados(a, b), r, "topicsRelated({a:?}, {b:?})");
        relacionados += usize::from(r);
    }
    assert!(
        relacionados > 500,
        "la muestra debe relacionar ({relacionados})"
    );
}

#[test]
fn clusters_de_topics_como_node() {
    let mut az = Azar::new(0x5EED_0407);
    const RAICES: &[&str] = &[
        "arquitectura",
        "debugging",
        "miura",
        "refactor",
        "grafo",
        "hooks",
    ];
    const SUFIJOS: &[&str] = &["", "-agentes", "-recall", "-x", "s", "-2"];
    let mut casos: Vec<Vec<ConteoDeTopic>> = Vec::new();
    for _ in 0..1500 {
        let k = az.hasta(14);
        casos.push(
            (0..k)
                .map(|_| {
                    let topic = if az.chance(10) {
                        // Errata de una raíz (se une por Dice, no por raíz).
                        az.elegir(RAICES).replacen('t', "tt", 1)
                    } else {
                        format!("{}{}", az.elegir(RAICES), az.elegir(SUFIJOS))
                    };
                    ConteoDeTopic {
                        topic,
                        n: 1 + az.hasta(5) as i64,
                    }
                })
                .collect(),
        );
    }
    let entrada = lista(casos.iter().map(|c| {
        lista(c.iter().map(|x| {
            let mut o = Objeto::new();
            o.insertar("topic", t(&x.topic));
            o.insertar("n", n(x.n as f64));
            Valor::Objeto(o)
        }))
    }));
    let r = evaluar_modulo(
        ORACULO,
        TOPICS,
        "return m.detectTopicClusters(caso);",
        &entrada,
    );
    let mut con_clusters = 0;
    for (c, e) in casos.iter().zip(r.como_lista().unwrap()) {
        let propio = detectar_clusters_de_topics(c);
        let esperado = e.como_lista().unwrap();
        assert_eq!(propio.len(), esperado.len(), "clusters de {c:?}");
        con_clusters += usize::from(!propio.is_empty());
        for (p, x) in propio.iter().zip(esperado) {
            assert_eq!(
                p.raiz,
                x.campo("stem").unwrap().como_texto().unwrap(),
                "{c:?}"
            );
            assert_eq!(
                p.total as f64,
                x.campo("total").unwrap().como_numero().unwrap()
            );
            let miembros = x.campo("topics").unwrap().como_lista().unwrap();
            assert_eq!(p.topics.len(), miembros.len());
            for (pm, xm) in p.topics.iter().zip(miembros) {
                assert_eq!(pm.topic, xm.campo("topic").unwrap().como_texto().unwrap());
                assert_eq!(pm.n as f64, xm.campo("n").unwrap().como_numero().unwrap());
            }
        }
    }
    assert!(
        con_clusters > 800,
        "la muestra debe formar clústeres ({con_clusters})"
    );
}
