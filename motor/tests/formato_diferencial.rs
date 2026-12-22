#![expect(
    clippy::expect_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de `formato` contra `src/formatters/SparkFormatter.js` y
//! `src/formatters/PreferencesFormatter.js` de Node (importados en solo lectura). El render es
//! texto determinista: se compara byte a byte el bloque completo, el índice, el plan de niveles,
//! el desempate por fecha, las secciones de puentes y Colmena y las preferencias, con casos fijos
//! de cada rama y miles al azar de semilla fija. Los parámetros que Node lee del entorno al
//! cargar el módulo se prueban con cuatro entornos distintos (por defecto, ajustado, con basura
//! y con valores límite). El reloj se falsea en Node (`Date.now`) y se pasa a Rust.
//!
//! Oráculo CONGELADO: `tests/datos/formato_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Los bloques de Sparks (cuatro entornos de 700 casos, 14 MB enteros) se guardan como una huella
//! por caso de `{tiers, bloque, completo, indice}`: ante una diferencia la prueba muestra lo propio,
//! no lo de Node. Ya no lanza `node`; tras borrarlo el JSON se mantiene como los vectores del
//! instalador (D-369): se edita a propósito revisando el diff. Plataforma: independiente.

mod comun;

/// Tabla única de textos que Rust dice distinto de Node (la misma que usan las pruebas del motor).
#[expect(
    dead_code,
    reason = "este fichero se comparte con las pruebas del motor; aquí solo se usa la tabla"
)]
#[path = "../src/herramientas/diferencial/textos.rs"]
mod textos;

const ORACULO: &str = "formato_diferencial_node.json";

use comun::colmena::render_en_forma_de_node;
use comun::congelado::{evaluar_huellas, evaluar_modulo, evaluar_modulo_con_env, huella_de_valor};
use comun::Azar;
use engram_motor::almacen::preferencias::{Conjunto, Entrada, Revision};
use engram_motor::almacen::IdMemoria;
use engram_motor::catalogo::entorno_de_node::{traducir, Traduccion};
use engram_motor::compat_js::iso_desde_ms;
use engram_motor::config::Config;
use engram_motor::formato::{
    desempate_por_fecha, fecha_corta, planificar_niveles, render_base_e_indice, render_bloque,
    render_completo, render_indice, render_puentes, render_resumen_colmena, Banda,
    CadenaDeSupersede, Nivel, NodoDeCadena, OpcionesRender, ParDePuente, ParametrosFormato,
    PuenteSaliente, Puentes, ResumenColmena, SeccionColmena, Spark, SparkDeColmena,
};
use engram_motor::json::{Objeto, Valor};
use std::collections::HashSet;

/// Atajo para escribir un id literal: un valor < 1 es un error del propio generador de la prueba.
fn idm(valor: i64) -> IdMemoria {
    IdMemoria::nuevo(valor).expect("id de prueba >= 1")
}

const MODULO: &str = "src/formatters/SparkFormatter.js";
/// Instante falseado en Node y pasado a Rust (2026-09-21 aprox.).
const AHORA: f64 = 1_790_000_000_000.0;
const DIA: f64 = 86_400_000.0;

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}
fn n(x: f64) -> Valor {
    Valor::Numero(x)
}
fn lista<I: IntoIterator<Item = Valor>>(v: I) -> Valor {
    Valor::Lista(v.into_iter().collect())
}
fn opcion_texto(v: &Option<String>) -> Valor {
    v.as_deref().map_or(Valor::Nulo, t)
}
fn opcion_num(v: Option<f64>) -> Valor {
    v.map_or(Valor::Nulo, n)
}

const FRAGMENTOS: &[&str] = &[
    "texto de ejemplo",
    "otra frase con ñ y tildes áéí",
    "emoji 😀",
    "línea\ncon salto",
    "`código` y **negrita**",
    "",
    " ",
    "x",
];

fn texto_al_azar(az: &mut Azar) -> String {
    let k = 1 + az.hasta(3);
    (0..k)
        .map(|_| *az.elegir(FRAGMENTOS))
        .collect::<Vec<_>>()
        .join(" ")
}

fn spark_al_azar(az: &mut Azar, id: i64) -> Spark {
    let creado_en = AHORA - (az.hasta(4000) as f64) * DIA / 10.0;
    let similitud = az
        .chance(92)
        .then(|| [0.5, 0.55, 0.6, 0.8, 0.8, 0.82, 0.9, 0.9][az.hasta(8)]);
    let alcanzado_por = match az.hasta(10) {
        0 => Some("entity_expansion".to_string()),
        1 => Some("semantic_expansion".to_string()),
        2 => Some("rrf".to_string()),
        _ => None,
    };
    let con_puntuacion = similitud.is_some() && az.chance(40);
    let supersede = az.chance(25).then(|| {
        let k = az.hasta(5);
        CadenaDeSupersede {
            cadena: (0..k)
                .map(|i| NodoDeCadena {
                    id: idm(id * 10 + i as i64),
                    es_el_resultado: az.chance(40),
                    es_cabeza: az.chance(30),
                })
                .collect(),
            trigger_de_cabeza: az
                .chance(70)
                .then(|| "trigger de la cabeza viva con ñ ".repeat(1 + az.hasta(5))),
            esta_superado: az.chance(50),
            id_de_cabeza: az.chance(80).then(|| idm(id * 100)),
        }
    });
    Spark {
        id: az.chance(95).then_some(idm(id)),
        trigger: texto_al_azar(az),
        leccion: texto_al_azar(az),
        evidencia: az.chance(60).then(|| texto_al_azar(az)),
        topic: [None, Some("a"), Some("a"), Some("b"), Some("")][az.hasta(5)].map(String::from),
        ambito: az
            .chance(50)
            .then(|| ["proy", "otro", ""][az.hasta(3)].to_string()),
        similitud,
        puntuacion: con_puntuacion.then(|| [0.3, 0.8, 0.800_000_1, 0.9][az.hasta(4)]),
        creado_en,
        creado_en_iso: iso_desde_ms(creado_en as i64),
        ultimo_recall: az
            .chance(50)
            .then(|| creado_en + (az.hasta(300) as f64) * DIA / 10.0),
        ultimo_util: az
            .chance(40)
            .then(|| creado_en + (az.hasta(300) as f64) * DIA / 10.0),
        volatilidad: az
            .chance(60)
            .then(|| [0.1, 0.3, 0.5, 0.7, 1.0][az.hasta(5)]),
        alcanzado_por,
        entidad_puente: az
            .chance(50)
            .then(|| ["grafo", "", "recall"][az.hasta(3)].to_string()),
        similitud_puente: az.chance(50).then(|| [0.7, 0.755, 0.9][az.hasta(3)]),
        tipo: az.chance(15).then(|| "prospective".to_string()),
        vence_en: az
            .chance(50)
            .then(|| AHORA + [-3.0, -1.0, 1.0, 5.0][az.hasta(4)] * DIA),
        // Node no las conocía.
        condicion: None,
        esperando_a: None,
        supersede,
    }
}

fn spark_a_valor(s: &Spark) -> Valor {
    let mut o = Objeto::new();
    if let Some(id) = s.id {
        o.insertar("id", n(id.valor() as f64));
    }
    o.insertar("trigger", t(&s.trigger));
    o.insertar("lesson", t(&s.leccion));
    o.insertar("evidence", opcion_texto(&s.evidencia));
    o.insertar("topic", opcion_texto(&s.topic));
    o.insertar("project_scope", opcion_texto(&s.ambito));
    if let Some(x) = s.similitud {
        o.insertar("similarity", n(x));
    }
    if let Some(x) = s.puntuacion {
        o.insertar("score", n(x));
    }
    o.insertar("created_at", n(s.creado_en));
    o.insertar("created_at_iso", t(&s.creado_en_iso));
    o.insertar("last_recalled_at", opcion_num(s.ultimo_recall));
    o.insertar("last_useful_at", opcion_num(s.ultimo_util));
    if let Some(v) = s.volatilidad {
        o.insertar("volatility", n(v));
    }
    if let Some(r) = &s.alcanzado_por {
        o.insertar("reached_by", t(r));
    }
    o.insertar("bridge_entity", opcion_texto(&s.entidad_puente));
    if let Some(x) = s.similitud_puente {
        o.insertar("bridge_similarity", n(x));
    }
    if let Some(tp) = &s.tipo {
        o.insertar("type", t(tp));
    }
    o.insertar("due_at", opcion_num(s.vence_en));
    if let Some(c) = &s.supersede {
        let mut co = Objeto::new();
        co.insertar(
            "chain",
            lista(c.cadena.iter().map(|x| {
                let mut no = Objeto::new();
                no.insertar("id", n(x.id.valor() as f64));
                no.insertar("is_match", Valor::Booleano(x.es_el_resultado));
                no.insertar("is_head", Valor::Booleano(x.es_cabeza));
                Valor::Objeto(no)
            })),
        );
        co.insertar("head_trigger", opcion_texto(&c.trigger_de_cabeza));
        co.insertar("is_superseded", Valor::Booleano(c.esta_superado));
        if let Some(h) = c.id_de_cabeza {
            co.insertar("head_id", n(h.valor() as f64));
        }
        o.insertar("supersede_chain", Valor::Objeto(co));
    }
    Valor::Objeto(o)
}

struct CasoRender {
    sparks: Vec<Spark>,
    detallado: bool,
    limite: Option<u32>,
    servidos: Option<HashSet<IdMemoria>>,
    compacta: bool,
    banda: Option<Banda>,
    precalcular: bool,
}

fn caso_al_azar(az: &mut Azar) -> CasoRender {
    let k = az.hasta(9);
    let sparks: Vec<Spark> = (0..k).map(|i| spark_al_azar(az, 1 + i as i64)).collect();
    let servidos = az.chance(40).then(|| {
        (0..4)
            .filter(|_| az.chance(50))
            .map(|i| idm(1 + i as i64))
            .collect::<HashSet<IdMemoria>>()
    });
    CasoRender {
        sparks,
        detallado: az.chance(55),
        limite: [None, Some(0), Some(1), Some(2), Some(5)][az.hasta(5)],
        servidos,
        compacta: az.chance(30),
        banda: match az.hasta(4) {
            0 => Some(Banda {
                delta: 0.05,
                suelo: Some(0.5),
            }),
            1 => Some(Banda {
                delta: 0.1,
                suelo: None,
            }),
            2 => Some(Banda {
                delta: f64::NAN,
                suelo: None,
            }),
            _ => None,
        },
        precalcular: az.chance(30),
    }
}

fn caso_a_valor(c: &CasoRender) -> Valor {
    let mut o = Objeto::new();
    o.insertar("matches", lista(c.sparks.iter().map(spark_a_valor)));
    o.insertar("verbose", Valor::Booleano(c.detallado));
    o.insertar("fullLimit", opcion_num(c.limite.map(f64::from)));
    o.insertar(
        "servedIds",
        c.servidos.as_ref().map_or(Valor::Nulo, |s| {
            let mut v: Vec<IdMemoria> = s.iter().copied().collect();
            v.sort_unstable();
            lista(v.into_iter().map(|i| n(i.valor() as f64)))
        }),
    );
    o.insertar("compactHeader", Valor::Booleano(c.compacta));
    o.insertar(
        "band",
        c.banda.map_or(Valor::Nulo, |b| {
            let mut bo = Objeto::new();
            bo.insertar(
                "delta",
                if b.delta.is_nan() {
                    Valor::Nulo
                } else {
                    n(b.delta)
                },
            );
            if let Some(f) = b.suelo {
                bo.insertar("floor", n(f));
            }
            Valor::Objeto(bo)
        }),
    );
    o.insertar("precalcular", Valor::Booleano(c.precalcular));
    Valor::Objeto(o)
}

/// Cuerpo común: arma las opciones, falsea el reloj y devuelve todo lo que se compara.
const CUERPO_RENDER: &str = "
Date.now = () => 1790000000000;
const opts = { verbose: caso.verbose };
if (caso.fullLimit !== null) opts.fullLimit = caso.fullLimit;
if (caso.servedIds !== null) opts.servedIds = new Set(caso.servedIds);
if (caso.compactHeader) opts.compactHeader = true;
if (caso.band !== null) opts.band = caso.band.delta === null ? { delta: NaN, floor: caso.band.floor } : caso.band;
const tiers = m.planTiers(caso.matches, opts);
if (caso.precalcular) opts.tiers = tiers;
return {
  tiers,
  bloque: m.renderBlock(caso.matches, opts),
  completo: m.renderFull(caso.matches, opts),
  indice: m.renderIndex(caso.matches, opts),
};
";

/// Los cuatro entornos de parámetros que se prueban.
fn entornos() -> Vec<Vec<(&'static str, &'static str)>> {
    vec![
        vec![],
        vec![
            ("MCP_MEMORY_HOOK_TARGET_BYTES", "700"),
            ("MCP_MEMORY_HOOK_FRESH_DAYS", "5"),
            ("MCP_MEMORY_HOOK_STALE_DAYS", "20"),
            ("MCP_MEMORY_HOOK_STALE_SMELL_DAYS", "40"),
        ],
        vec![
            ("MCP_MEMORY_HOOK_TARGET_BYTES", "abc"),
            ("MCP_MEMORY_HOOK_FRESH_DAYS", "x"),
            ("MCP_MEMORY_HOOK_STALE_SMELL_VOLATILITY", "0.2"),
            ("MCP_MEMORY_HOOK_REFINE_SIM_DELTA", "0.2"),
            ("MCP_MEMORY_HOOK_REFINE_DAYS_MIN", "0"),
        ],
        vec![
            ("MCP_MEMORY_HOOK_TARGET_BYTES", "0"),
            ("MCP_MEMORY_HOOK_FRESH_DAYS", "12abc"),
            ("MCP_MEMORY_HOOK_STALE_DAYS", "  90"),
            ("MCP_MEMORY_HOOK_REFINE_SIM_DELTA", "0.5x"),
            ("MCP_MEMORY_HOOK_TIEBREAK_SCORE_DELTA", "0.5"),
        ],
    ]
}

/// Los parámetros de Rust para el entorno de Node `env`, llevado al texto con el mismo efecto
/// (D-731, `catalogo::entorno_de_node`); `None` si algún valor no tiene equivalente en Rust (un
/// `NaN` que Node arrastraba, un valor fuera del rango del catálogo) y el entorno no se compara.
fn parametros(env: &[(&str, &str)]) -> Option<ParametrosFormato> {
    let mut pares = Vec::new();
    for (k, v) in env {
        match traducir(k, v) {
            Traduccion::Texto(t) => pares.push((k.to_string(), t)),
            Traduccion::NoComparable => return None,
        }
    }
    Some(ParametrosFormato::desde_config(&Config::desde_pares(pares)))
}

fn opciones_de<'a>(c: &'a CasoRender, niveles: Option<&'a [Nivel]>) -> OpcionesRender<'a> {
    OpcionesRender {
        detallado: c.detallado,
        limite_completos: c.limite,
        servidos: c.servidos.as_ref(),
        cabecera_compacta: c.compacta,
        niveles,
        banda: c.banda,
        reparto: None,
    }
}

fn nivel_a_texto(nv: Nivel) -> &'static str {
    match nv {
        Nivel::Completo => "full",
        Nivel::Indice => "index",
        Nivel::Servido => "stub",
    }
}

#[test]
fn bloques_de_sparks_como_node() {
    let mut az = Azar::new(0x5EED_0801);
    let (mut completos, mut indices, mut escalonados, mut con_servidos) = (0, 0, 0, 0);
    let mut no_comparables = 0;
    for env in entornos() {
        let casos: Vec<CasoRender> = (0..700).map(|_| caso_al_azar(&mut az)).collect();
        let entrada = lista(casos.iter().map(caso_a_valor));
        // Huellas: la respuesta entera de los cuatro entornos pesa unos 11 MB; cada caso se reduce a la
        // huella de `{tiers, bloque, completo, indice}`.
        let esperado = evaluar_huellas(ORACULO, Some(MODULO), CUERPO_RENDER, &entrada, &env, None);
        assert_eq!(esperado.len(), casos.len());
        let Some(p) = parametros(&env) else {
            no_comparables += 1;
            continue;
        };
        for (c, e) in casos.iter().zip(&esperado) {
            let tiers = planificar_niveles(&c.sparks, &opciones_de(c, None));
            let precalculados = c.precalcular.then_some(tiers.as_slice());
            let opciones = opciones_de(c, precalculados);
            let completo = render_completo(&c.sparks, &opciones, &p, AHORA);
            let indice = render_indice(&c.sparks, &opciones, &p, AHORA);
            let bloque = render_bloque(&c.sparks, &opciones, &p, AHORA);
            // Del lado de Node solo hay huellas: el texto que diverge se lleva aquí a su forma.
            let como_node = |t: &str| {
                textos::TEXTOS_DIVERGENTES
                    .iter()
                    .filter(|(d, _, _)| *d == "pendientes")
                    .fold(t.to_string(), |t, (_, node, rust)| t.replace(rust, node))
            };
            let propio = Valor::Objeto(Objeto::desde_pares(vec![
                (
                    "tiers".to_string(),
                    lista(
                        tiers
                            .iter()
                            .map(|x| Valor::Texto(nivel_a_texto(*x).to_string())),
                    ),
                ),
                ("bloque".to_string(), Valor::Texto(como_node(&bloque))),
                ("completo".to_string(), Valor::Texto(como_node(&completo))),
                ("indice".to_string(), Valor::Texto(como_node(&indice))),
            ]));
            assert_eq!(
                &huella_de_valor(&propio),
                e,
                "{env:?} detallado={} con {} sparks: {propio:?}",
                c.detallado,
                c.sparks.len()
            );
            if bloque == indice && !c.detallado && !c.sparks.is_empty() {
                indices += 1;
            }
            if bloque == completo {
                completos += 1;
            }
            if c.detallado && (c.limite.is_some_and(|l| l > 0) || c.servidos.is_some()) {
                escalonados += 1;
            }
            if tiers.contains(&Nivel::Servido) {
                con_servidos += 1;
            }
        }
    }
    // D-731 ejercido: algún entorno de Node no tiene equivalente en Rust y se salta.
    assert!(no_comparables >= 1, "ningún entorno sin equivalente");
    // El entorno con `MCP_MEMORY_HOOK_TARGET_BYTES=700` (por debajo del mínimo de 1000 del
    // catálogo) era el que daba el nivel índice; sin equivalente en Rust ya no se compara aquí
    // (D-731), y con él la mitad de la muestra. El nivel índice lo siguen cubriendo las pruebas
    // propias del render.
    assert!(completos > 500, "completos {completos}, índices {indices}");
    assert!(
        escalonados > 150 && con_servidos > 100,
        "{escalonados}/{con_servidos}"
    );
}

#[test]
fn desempate_por_fecha_como_node() {
    let mut az = Azar::new(0x5EED_0802);
    for env in entornos() {
        let casos: Vec<Vec<Spark>> = (0..600)
            .map(|_| {
                let k = az.hasta(9);
                (0..k)
                    .map(|i| {
                        let mut s = spark_al_azar(&mut az, 1 + i as i64);
                        s.id = Some(idm(1 + i as i64));
                        s.puntuacion = Some([0.80, 0.805, 0.81, 0.82, 0.9, 0.8][az.hasta(6)]);
                        s.creado_en = AHORA - az.hasta(5) as f64 * DIA;
                        s
                    })
                    .collect()
            })
            .collect();
        let entrada = lista(casos.iter().map(|c| lista(c.iter().map(spark_a_valor))));
        let esperado = evaluar_modulo_con_env(
            ORACULO,
            MODULO,
            "m.applyDateTiebreak(caso); return caso.map(x => x.id);",
            &entrada,
            &env,
        );
        let Some(p) = parametros(&env) else {
            continue;
        };
        let mut con_cambios = 0;
        for (c, e) in casos.iter().zip(esperado.como_lista().unwrap()) {
            let mut propio = c.clone();
            desempate_por_fecha(&mut propio, &p);
            let ids: Vec<f64> = propio
                .iter()
                .map(|s| s.id.unwrap().valor() as f64)
                .collect();
            let nodo: Vec<f64> = e
                .como_lista()
                .unwrap()
                .iter()
                .map(|x| x.como_numero().unwrap())
                .collect();
            assert_eq!(ids, nodo, "{env:?}");
            let originales: Vec<f64> = c.iter().map(|s| s.id.unwrap().valor() as f64).collect();
            con_cambios += usize::from(ids != originales);
        }
        assert!(
            con_cambios > 30,
            "la muestra debe reordenar ({con_cambios})"
        );
    }
}

#[test]
fn fecha_corta_como_node() {
    let mut az = Azar::new(0x5EED_0803);
    let mut casos: Vec<i64> = (0..4000)
        .map(|_| (az.siguiente() % 4_000_000_000_000) as i64)
        .collect();
    casos.extend([0, 1, 59_999, 60_000, 951_782_400_000, 1_790_000_000_000]);
    let r = evaluar_modulo(
        ORACULO,
        MODULO,
        "return m.fechaCorta(caso);",
        &lista(casos.iter().map(|c| n(*c as f64))),
    );
    for (c, e) in casos.iter().zip(r.como_lista().unwrap()) {
        assert_eq!(fecha_corta(*c), e.como_texto().unwrap(), "fechaCorta({c})");
    }
}

#[test]
fn puentes_como_node() {
    let mut az = Azar::new(0x5EED_0804);
    let casos: Vec<Puentes> = (0..1500)
        .map(|_| Puentes {
            pares: (0..az.hasta(4))
                .map(|_| ParDePuente {
                    a: idm(1 + az.hasta(50) as i64),
                    b: idm(1 + az.hasta(50) as i64),
                    etiqueta: texto_al_azar(&mut az),
                })
                .collect(),
            hacia_fuera: (0..az.hasta(3))
                .map(|_| PuenteSaliente {
                    entidad: texto_al_azar(&mut az),
                    otros: az.hasta(4) as i64,
                })
                .collect(),
        })
        .collect();
    let entrada = lista(casos.iter().map(|c| {
        let mut o = Objeto::new();
        o.insertar(
            "pairs",
            lista(c.pares.iter().map(|p| {
                let mut x = Objeto::new();
                x.insertar("a", n(p.a.valor() as f64));
                x.insertar("b", n(p.b.valor() as f64));
                x.insertar("kind", t("k"));
                x.insertar("label", t(&p.etiqueta));
                Valor::Objeto(x)
            })),
        );
        o.insertar(
            "outward",
            lista(c.hacia_fuera.iter().map(|p| {
                let mut x = Objeto::new();
                x.insertar("entity", t(&p.entidad));
                x.insertar("others", n(p.otros as f64));
                Valor::Objeto(x)
            })),
        );
        Valor::Objeto(o)
    }));
    let esperado = evaluar_modulo(ORACULO, MODULO, "return m.renderBridges(caso);", &entrada);
    for (c, e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        assert_eq!(render_puentes(c), e.como_texto().unwrap(), "{c:?}");
    }
}

#[test]
fn colmena_como_node() {
    let mut az = Azar::new(0x5EED_0805);
    let enteros = |az: &mut Azar| az.chance(60).then(|| az.hasta(4) as i64);
    let casos: Vec<SeccionColmena> = (0..2000)
        .map(|_| SeccionColmena {
            sparks: (0..az.hasta(4))
                .map(|_| SparkDeColmena {
                    dueno: [None, Some("ana"), Some("")][az.hasta(3)].map(String::from),
                    par: [None, Some("par1"), Some("")][az.hasta(3)].map(String::from),
                    trigger: texto_al_azar(&mut az),
                    leccion: texto_al_azar(&mut az),
                    evidencia: az.chance(50).then(|| texto_al_azar(&mut az)),
                    sim: az
                        .chance(70)
                        .then(|| [0.1234, 0.5, 0.9996, 1.0][az.hasta(4)]),
                })
                .collect(),
            nodos: enteros(&mut az),
            recibidos: enteros(&mut az),
            ya_locales: enteros(&mut az),
            ms: az
                .chance(60)
                .then(|| [0.4, 0.5, 1.5, 2.5, 123.456, 9999.5][az.hasta(6)]),
        })
        .collect();
    let entrada = lista(casos.iter().map(|c| {
        let mut o = Objeto::new();
        o.insertar(
            "sparks",
            lista(c.sparks.iter().map(|s| {
                let mut x = Objeto::new();
                x.insertar("owner", opcion_texto(&s.dueno));
                x.insertar("peer", opcion_texto(&s.par));
                x.insertar("trigger", t(&s.trigger));
                x.insertar("lesson", t(&s.leccion));
                x.insertar("evidence", opcion_texto(&s.evidencia));
                x.insertar("sim", opcion_num(s.sim));
                Valor::Objeto(x)
            })),
        );
        for (k, v) in [
            ("peers", c.nodos),
            ("received", c.recibidos),
            ("alreadyLocal", c.ya_locales),
        ] {
            if let Some(v) = v {
                o.insertar(k, n(v as f64));
            }
        }
        if let Some(ms) = c.ms {
            o.insertar("ms", n(ms));
        }
        Valor::Objeto(o)
    }));
    let esperado = evaluar_modulo(ORACULO, MODULO, "return m.renderHive(caso);", &entrada);
    let mut con_seccion = 0;
    for (c, e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        let propio = render_en_forma_de_node(c);
        assert_eq!(propio, e.como_texto().unwrap(), "{c:?}");
        con_seccion += usize::from(!propio.is_empty());
    }
    assert!(con_seccion > 1000, "{con_seccion}");
}

#[test]
fn resumen_de_colmena_como_node() {
    let mut az = Azar::new(0x5EED_0806);
    let estados = [
        Some("sin_conexion"),
        Some("timeout"),
        Some("error"),
        Some("ok"),
        Some("ok"),
        Some("ok"),
        Some("otro"),
        None,
    ];
    let casos: Vec<ResumenColmena> = (0..3000)
        .map(|_| ResumenColmena {
            estado: az.elegir(&estados).map(String::from),
            recibidos: az.chance(70).then(|| az.hasta(4) as i64 - 1),
            ofertas: az.chance(70).then(|| az.hasta(4) as i64 - 1),
            ms: az
                .chance(60)
                .then(|| [0.4, 0.5, 1.5, 2.5, 123.456][az.hasta(5)]),
            error: [None, Some("fallo X"), Some("")][az.hasta(3)].map(String::from),
        })
        .collect();
    let entrada = lista(casos.iter().map(|c| {
        let mut o = Objeto::new();
        if let Some(e) = &c.estado {
            o.insertar("estado", t(e));
        }
        if let Some(r) = c.recibidos {
            o.insertar("received", n(r as f64));
        }
        if let Some(r) = c.ofertas {
            o.insertar("ofertas", n(r as f64));
        }
        if let Some(ms) = c.ms {
            o.insertar("ms", n(ms));
        }
        if let Some(e) = &c.error {
            o.insertar("error", t(e));
        }
        Valor::Objeto(o)
    }));
    let esperado = evaluar_modulo(
        ORACULO,
        MODULO,
        "return m.renderHiveResumen(caso);",
        &entrada,
    );
    for (c, e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        assert_eq!(render_resumen_colmena(c), e.como_texto().unwrap(), "{c:?}");
    }
}

#[test]
fn preferencias_como_node() {
    let mut az = Azar::new(0x5EED_0807);
    // El oráculo congelado es el render de la LISTA que se le da, en su orden: la base de un conjunto
    // sin capas lo renderiza igual (el orden canónico lo pone el dueño del conjunto al leerlo, no
    // el render), así que sigue siendo válido tras las capas de la 5.1.0.
    let casos: Vec<Conjunto> = (0..500)
        .map(|_| Conjunto {
            revision: Revision::CERO,
            capas: Vec::new(),
            entradas: (0..az.hasta(5))
                .map(|i| Entrada {
                    id: idm(i as i64 + 1),
                    capa: None,
                    orden: None,
                    trigger: texto_al_azar(&mut az),
                    lesson: texto_al_azar(&mut az),
                })
                .collect(),
        })
        .collect();
    let entrada = lista(casos.iter().map(|c| {
        lista(c.entradas.iter().map(|p| {
            let mut o = Objeto::new();
            o.insertar("id", n(p.id.valor() as f64));
            o.insertar("trigger", t(&p.trigger));
            o.insertar("lesson", t(&p.lesson));
            Valor::Objeto(o)
        }))
    }));
    let esperado = evaluar_modulo(
        ORACULO,
        "src/formatters/PreferencesFormatter.js",
        "return m.renderPreferencesMarkdown(caso);",
        &entrada,
    );
    for (c, e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        assert_eq!(render_base_e_indice(c), e.como_texto().unwrap());
    }
}
