//! Prueba DIFERENCIAL de `adn` (cargador y compositor) contra `src/adn.js` y
//! `src/AdnComposer.js` de Node (importados en solo lectura): lo que exporta el cargador sobre
//! el genoma real, el bloque markdown por clase y los taps por perfil, sobre el genoma real y
//! sobre genomas al azar de semilla fija (acentos, emojis, saltos de línea, taps ausentes).
//!
//! Oráculo CONGELADO: `tests/datos/adn_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Ya no lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369):
//! se edita a propósito revisando el diff. Plataforma: independiente.
//!
//! DIFERENCIA DELIBERADA CON NODE desde la 5.1.0 (fase 3 de las capas, spec 7.5): las lecciones adn-013 y adn-021 de `recursos/adn.json` nombran ahora las capas de preferencias (`get_preferences(capa)`). El oráculo se editó a propósito sustituyendo esas dos lecciones, tanto en el genoma que viaja como argumento como en lo que Node respondió; regenerarlo desde Node perdería el cambio, así que NO se regenera. Además la versión del genoma pasó de 1.27 a 1.28 (adn-013 y adn-021 llevan la nota v1.28 en su evidencia, convención del genoma: cada edición de una lección sube la versión): se editó a propósito esa cifra en el oráculo, y regenerarlo desde Node la perdería.
//!
//! DIFERENCIA DELIBERADA CON NODE (genoma 1.29): el genoma suma el reflejo adn-039 y las referencias adn-024, adn-025, adn-026 y adn-040. El oráculo se editó a propósito con esas piezas y la versión nueva; NO se regenera.
//!
//! DIFERENCIA DELIBERADA CON NODE (genoma 1.30): el genoma suma el reflejo adn-041 y adn-038 se acorta. El oráculo se editó a propósito en esos textos; NO se regenera.

mod comun;

const ORACULO: &str = "adn_diferencial_node.json";

use comun::congelado::evaluar_modulo;
use comun::{raiz_repo, Azar};
use engram_motor::adn::compositor::{componer_para, render_bloque, Seleccion};
use engram_motor::adn::{Adn, Clase, Spark};
use engram_motor::json::{Objeto, Valor};

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}
fn obj(pares: Vec<(&str, Valor)>) -> Valor {
    Valor::Objeto(Objeto::desde_pares(
        pares.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    ))
}
fn opcional(o: &Option<String>) -> Valor {
    o.as_deref().map_or(Valor::Nulo, t)
}

/// Spark de Rust como lo ve la prueba: los campos que `src/adn.js` conserva y proyecta.
fn proyeccion(s: &Spark) -> Valor {
    obj(vec![
        ("id", t(&s.id)),
        ("trigger", t(&s.trigger)),
        ("lesson", t(&s.lesson)),
        (
            "kind",
            if s.clase == Clase::Reflejo {
                t("reflex")
            } else {
                Valor::Nulo
            },
        ),
        ("event", opcional(&s.event)),
        ("matcher", opcional(&s.matcher)),
        ("tap", opcional(&s.tap)),
    ])
}

#[test]
fn el_cargador_da_lo_mismo_que_adn_js() {
    let raiz = raiz_repo();
    let adn = Adn::de_raiz(&raiz).unwrap();
    // El cuerpo proyecta lo mismo que `proyeccion`: undefined/ausente -> null, `kind` solo si lo
    // lleva (los de la referencia no lo traen). JSON.stringify descarta `undefined`, así que se
    // normaliza explícitamente.
    let cuerpo = "const p = (s) => ({ id: s.id, trigger: s.trigger, lesson: s.lesson, \
        kind: s.kind ?? null, event: s.event ?? null, matcher: s.matcher ?? null, tap: s.tap ?? null }); \
        return { version: m.ADN_VERSION, referencia: m.ENGRAM_REFERENCE.map(p), \
        reflejos: m.ENGRAM_REFLEXES.map(p), conjunto: m.SUGO_ENGRAM_ADN.map(p) };";
    let salida = evaluar_modulo(
        ORACULO,
        "src/adn.js",
        cuerpo,
        &Valor::Lista(vec![Valor::Nulo]),
    );
    let nodo = salida.como_lista().unwrap()[0].clone();

    // Los reflejos de Node NO llevan `kind` en `ENGRAM_REFLEXES` (se re-marca solo en el
    // conjunto): se compara cada lista con su forma.
    let sin_kind = |s: &Spark| {
        let mut c = s.clone();
        c.clase = Clase::Referencia;
        proyeccion(&c)
    };
    let esperado = obj(vec![
        ("version", t(&adn.version)),
        (
            "referencia",
            Valor::Lista(adn.referencia.iter().map(sin_kind).collect()),
        ),
        (
            "reflejos",
            Valor::Lista(adn.reflejos.iter().map(sin_kind).collect()),
        ),
        (
            "conjunto",
            Valor::Lista(adn.conjunto().map(proyeccion).collect()),
        ),
    ]);
    assert_eq!(nodo, esperado);
    assert!(adn.referencia.len() >= 10 && adn.reflejos.len() >= 10);
}

const EVENTOS: &[&str] = &[
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "UserPromptSubmit",
    "Stop",
    "SessionStart",
];
const CAPACIDADES: &[&str] = &["PUSH", "PULL", "N/A", "OBS"];
const PIEZAS: &[&str] = &[
    "alfa",
    "Ñandú",
    "café",
    "🙂",
    "línea\nnueva",
    "  espacios  ",
    "comillas \"x\"",
    "`tick`",
    "**negrita**",
    "adn-011",
    "",
    "·",
    "\t",
    "\\barra",
];

fn texto_azar(a: &mut Azar, no_vacio: bool) -> String {
    let n = 1 + a.hasta(3);
    let mut s = String::new();
    for _ in 0..n {
        s.push_str(a.elegir(PIEZAS));
    }
    if no_vacio && s.is_empty() {
        s.push('x');
    }
    s
}

fn spark_azar(a: &mut Azar, i: usize, clase: Clase) -> Spark {
    let con_tap = clase == Clase::Reflejo && a.chance(60);
    Spark {
        id: format!("adn-{i:03}"),
        trigger: texto_azar(a, false),
        lesson: texto_azar(a, false),
        clase,
        event: con_tap.then(|| a.elegir(EVENTOS).to_string()),
        matcher: (con_tap && a.chance(50)).then(|| texto_azar(a, true)),
        tap: con_tap.then(|| texto_azar(a, true)),
    }
}

/// Nodo equivalente de un Spark: los campos opcionales ausentes salen sin clave o con cadena
/// vacía (los dos son `falsy` en JS), según el azar, para ejercitar ambas ramas.
fn spark_a_js(a: &mut Azar, s: &Spark) -> Valor {
    let mut pares = vec![
        ("id", t(&s.id)),
        ("trigger", t(&s.trigger)),
        ("lesson", t(&s.lesson)),
    ];
    if s.clase == Clase::Reflejo {
        pares.push(("kind", t("reflex")));
    }
    for (nombre, valor) in [
        ("event", &s.event),
        ("matcher", &s.matcher),
        ("tap", &s.tap),
    ] {
        match valor {
            Some(v) => pares.push((nombre, t(v))),
            None if a.chance(50) => pares.push((nombre, t(""))),
            None => {}
        }
    }
    obj(pares)
}

/// Piezas del genoma que no existían cuando se congeló el oráculo.
const GENOMA_POSTERIOR: [&str; 6] = [
    "adn-024", "adn-025", "adn-026", "adn-039", "adn-040", "adn-041",
];

#[test]
fn composicion_y_bloques_igual_que_adn_composer() {
    let raiz = raiz_repo();
    let real = Adn::de_raiz(&raiz).unwrap();
    let mut a = Azar::new(0xAD17_C0DE);

    let mut genomas: Vec<Adn> = vec![real];
    // Casos fijos de rama: genoma vacío, solo referencia y solo reflejos.
    genomas.push(Adn {
        version: "0".into(),
        referencia: vec![],
        reflejos: vec![],
    });
    genomas.push(Adn {
        version: "0".into(),
        referencia: vec![spark_azar(&mut a, 1, Clase::Referencia)],
        reflejos: vec![],
    });
    genomas.push(Adn {
        version: "0".into(),
        referencia: vec![],
        reflejos: vec![spark_azar(&mut a, 2, Clase::Reflejo)],
    });
    for _ in 0..300 {
        let nr = a.hasta(5);
        let nf = a.hasta(8);
        genomas.push(Adn {
            version: "x".into(),
            referencia: (0..nr)
                .map(|i| spark_azar(&mut a, i, Clase::Referencia))
                .collect(),
            reflejos: (0..nf)
                .map(|i| spark_azar(&mut a, 100 + i, Clase::Reflejo))
                .collect(),
        });
    }

    let mut casos = Vec::new();
    let mut perfiles = Vec::new();
    // Las piezas posteriores al congelado gastan su propio azar: así el guion del resto de casos
    // (y lo que Node respondió a cada uno) sigue siendo el grabado.
    let mut aparte = Azar::new(0x0A1D_0129);
    for g in &genomas {
        let sparks: Vec<Valor> = g
            .conjunto()
            .map(|s| {
                let posterior = GENOMA_POSTERIOR.contains(&s.id.as_str());
                spark_a_js(if posterior { &mut aparte } else { &mut a }, s)
            })
            .collect();
        // Perfil al azar: cada evento recibe una capacidad (o falta del todo).
        let mut perfil = Vec::new();
        let mut pares = Vec::new();
        for ev in EVENTOS {
            if a.chance(85) {
                let c = *a.elegir(CAPACIDADES);
                perfil.push((ev.to_string(), c));
                pares.push((*ev, t(c)));
            }
        }
        perfiles.push(perfil);
        casos.push(obj(vec![
            ("sparks", Valor::Lista(sparks)),
            ("perfil", obj(pares)),
        ]));
    }

    let cuerpo = "const c = new m.AdnComposer(caso.sparks); \
        const comp = c.composeFor(caso.perfil); \
        return { reflex: c.renderBlock({ kind: 'reflex' }), reference: c.renderBlock({ kind: 'reference' }), \
        all: c.renderBlock({ kind: 'all' }), def: c.renderBlock(), boot: comp.bootBlock, taps: comp.taps };";
    let salida = evaluar_modulo(ORACULO, "src/AdnComposer.js", cuerpo, &Valor::Lista(casos));
    let nodo = salida.como_lista().unwrap();
    assert_eq!(nodo.len(), genomas.len());

    let mut con_taps = 0;
    for ((g, perfil), esperado) in genomas.iter().zip(perfiles.iter()).zip(nodo.iter()) {
        let comp = componer_para(g, |ev| perfil.iter().any(|(e, c)| e == ev && *c == "PUSH"));
        let taps = obj(comp
            .taps
            .iter()
            .map(|(ev, lista)| {
                (
                    ev.as_str(),
                    Valor::Lista(
                        lista
                            .iter()
                            .map(|x| {
                                obj(vec![
                                    ("id", t(&x.id)),
                                    ("tap", t(&x.tap)),
                                    ("matcher", t(&x.matcher)),
                                ])
                            })
                            .collect(),
                    ),
                )
            })
            .collect());
        if !comp.taps.is_empty() {
            con_taps += 1;
        }
        let propio = obj(vec![
            ("reflex", t(&render_bloque(g, Seleccion::Reflejos))),
            ("reference", t(&render_bloque(g, Seleccion::Referencia))),
            ("all", t(&render_bloque(g, Seleccion::Todo))),
            ("def", t(&render_bloque(g, Seleccion::Todo))),
            ("boot", t(&comp.bloque_arranque)),
            ("taps", taps),
        ]);
        assert_eq!(&propio, esperado);
    }
    // Sanidad de la propia prueba: hubo casos con taps (si no, solo se compararía vacío).
    assert!(con_taps > 50, "pocos casos con taps: {con_taps}");
}
