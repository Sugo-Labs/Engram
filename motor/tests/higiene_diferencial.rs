//! Prueba DIFERENCIAL de la higiene de sesión (`hooks::higiene`) contra `src/session-hygiene.js`
//! de Node (importado en solo lectura): ventana por modelo, umbrales, redacción del aviso,
//! lectura de cabeza y cola de transcripts de verdad (modelo, marca `[1m]`, tokens reales del
//! `usage`, UTF-8 inválido, ficheros mayores y menores de dos ventanas) y la comprobación
//! completa con su límite de frecuencia por (sesión, nivel). Casos fijos de cada rama y miles al
//! azar de semilla fija.
//!
//! Oráculo CONGELADO: `tests/datos/higiene_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! Las carpetas de los casos viajan como árbol y sus rutas como la marca `{{RAIZ}}`. Ya no lanza
//! `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369): se edita a
//! propósito revisando el diff. Plataforma: independiente, salvo la lectura de transcripts (solo
//! Windows, ver `lectura_de_transcripts_igual_que_node`).

mod comun;
/// Tabla única de textos que Rust dice distinto de Node (la misma que usan las pruebas del motor).
#[expect(
    dead_code,
    reason = "cada sitio que incluye la tabla usa solo una de sus dos funciones"
)]
#[path = "../src/herramientas/diferencial/textos.rs"]
mod textos;

const ORACULO: &str = "higiene_diferencial_node.json";

use comun::congelado::{evaluar_modulo, evaluar_modulo_en};
use comun::{dir_temporal, primera_diferencia, Azar};
use engram_motor::catalogo::entorno_de_node::{traducir, Traduccion};
use engram_motor::config::Config;
use engram_motor::hooks::higiene::{
    comprobar, redactar_aviso, umbrales, ventana_para_modelo, Nivel,
};
#[cfg(windows)]
use engram_motor::hooks::higiene::{detectar_modelo, resolver_ventana, tokens_reales};
use engram_motor::hooks::Contexto;
use engram_motor::json::{escribir, leer, Objeto, Valor};
use engram_motor::rutas::Rutas;
use std::path::Path;

/// Lo que respondió Node con las divergencias de texto declaradas aplicadas (D-726: el aviso de
/// higiene manda a `handoff set`).
#[expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
fn en_rust(nodo: Valor) -> Valor {
    leer(&textos::a_texto_de_rust(&escribir(&nodo).unwrap())).unwrap()
}

fn t(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}
fn n(x: f64) -> Valor {
    Valor::Numero(x)
}
fn obj(pares: Vec<(&str, Valor)>) -> Valor {
    Valor::Objeto(Objeto::desde_pares(
        pares.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    ))
}
fn lista<I: IntoIterator<Item = Valor>>(v: I) -> Valor {
    Valor::Lista(v.into_iter().collect())
}
fn opcion_n(o: Option<f64>) -> Valor {
    o.map_or(Valor::Nulo, Valor::Numero)
}
#[cfg(windows)]
fn opcion_t(o: Option<&str>) -> Valor {
    o.map_or(Valor::Nulo, t)
}

const MODELOS: &[&str] = &[
    "claude-fable-5",
    "claude-opus-4-8",
    "claude-opus-5",
    "claude-sonnet-5-5[1M]",
    "claude-sonnet-5-5[1m]",
    "CLAUDE-MYTHOS-1",
    "claude-haiku",
    "",
    "opus-5-preview",
    "gemini",
    "fable",
    "x[1m",
];

const VALORES_ENV: &[&str] = &[
    "",
    "abc",
    "0",
    "-5",
    "500000",
    "1e6",
    "12k",
    " 7",
    "+9",
    "100",
    "2000",
    "99999999999999999999",
];

fn entorno_azar(a: &mut Azar, claves: &[&str]) -> Vec<(String, String)> {
    let mut salida = Vec::new();
    for k in claves {
        if a.chance(40) {
            salida.push((k.to_string(), a.elegir(VALORES_ENV).to_string()));
        }
    }
    salida
}

/// El entorno de Node `e` con el texto de mismo efecto en Rust (D-731,
/// `catalogo::entorno_de_node`); `None` si algún valor no tiene equivalente (p. ej. un umbral por
/// debajo del mínimo del catálogo, que Node obedecía) y el caso no se compara.
fn a_rust(e: &[(String, String)]) -> Option<Vec<(String, String)>> {
    e.iter()
        .map(|(k, v)| match traducir(k, v) {
            Traduccion::Texto(t) => Some((k.clone(), t)),
            Traduccion::NoComparable => None,
        })
        .collect()
}

fn env_a_valor(e: &[(String, String)]) -> Valor {
    obj(e.iter().map(|(k, v)| (k.as_str(), t(v))).collect())
}

#[test]
fn ventana_umbrales_y_aviso_igual_que_node() {
    let mut a = Azar::new(0x4A61_E4E1);
    // Ventana por modelo.
    let mut modelos: Vec<Valor> = MODELOS.iter().map(|m| t(m)).collect();
    modelos.push(Valor::Nulo);
    modelos.push(n(3.0));
    let nodo = evaluar_modulo(
        ORACULO,
        "src/session-hygiene.js",
        "return m.contextWindowForModel(caso);",
        &lista(modelos.clone()),
    );
    let esperado = lista(
        modelos
            .iter()
            .map(|v| n(ventana_para_modelo(v.como_texto()))),
    );
    assert_eq!(nodo, esperado);

    // Umbrales: entorno al azar y ventana al azar (las dos conocidas, otra y override raro).
    let ventanas = [200_000.0, 1_000_000.0, 123_456.0, 0.0];
    let claves = ["ENGRAM_HYGIENE_WARN_TOKENS", "ENGRAM_HYGIENE_ALERT_TOKENS"];
    let mut entornos = Vec::new();
    let mut casos = Vec::new();
    for _ in 0..3000 {
        let e = entorno_azar(&mut a, &claves);
        let v = *a.elegir(&ventanas);
        casos.push(obj(vec![("env", env_a_valor(&e)), ("v", n(v))]));
        entornos.push((e, v));
    }
    let nodo = evaluar_modulo(
        ORACULO,
        "src/session-hygiene.js",
        "const r = m.hygieneThresholds(caso.env, caso.v); return [r.warn, r.alert];",
        &lista(casos),
    );
    let mut no_comparables = 0;
    for ((e, v), de_node) in entornos.iter().zip(nodo.como_lista().unwrap()) {
        let Some(e) = a_rust(e) else {
            no_comparables += 1;
            continue;
        };
        let (w, al) = umbrales(&Config::desde_pares(e), *v);
        assert_eq!(de_node, &lista([n(w), n(al)]));
    }
    assert!(no_comparables >= 1, "D-731 sin ejercer");

    // Redacción del aviso: tokens (incluidos nulos, empates de redondeo y enormes), nivel y ventana.
    let tokens = [
        None,
        Some(0.0),
        Some(499.0),
        Some(500.0),
        Some(1500.0),
        Some(90_000.0),
        Some(163_999.5),
        Some(2.5e9),
        Some(-1200.0),
    ];
    let ventanas: [Option<f64>; 5] = [
        None,
        Some(0.0),
        Some(200_000.0),
        Some(1_000_000.0),
        Some(-5.0),
    ];
    let mut casos = Vec::new();
    let mut esperados = Vec::new();
    for tok in tokens {
        for v in ventanas {
            for nivel in ["alert", "warn", "otro"] {
                casos.push(obj(vec![
                    ("tok", opcion_n(tok)),
                    ("v", opcion_n(v)),
                    ("nivel", t(nivel)),
                ]));
                let nivel_rust = if nivel == "alert" {
                    Nivel::Alto
                } else {
                    Nivel::Aviso
                };
                esperados.push(t(&redactar_aviso(tok, nivel_rust, v)));
            }
        }
    }
    let nodo = evaluar_modulo(
        ORACULO,
        "src/session-hygiene.js",
        "return m.buildHygieneNotice(caso.tok, caso.nivel, caso.v);",
        &lista(casos),
    );
    assert_eq!(en_rust(nodo), lista(esperados));
}

/// Línea de asistente con `usage` en alguna de sus formas.
fn linea_asistente(a: &mut Azar) -> Vec<u8> {
    let campo = |a: &mut Azar, nombre: &str| -> String {
        match a.hasta(6) {
            0 => String::new(),
            1 => format!(r#","{nombre}":null"#),
            2 => format!(r#","{nombre}":0"#),
            _ => format!(r#","{nombre}":{}"#, a.hasta(200_000)),
        }
    };
    let modelo = if a.chance(70) {
        format!(r#""model":"{}","#, a.elegir(MODELOS))
    } else {
        String::new()
    };
    let usage = if a.chance(90) {
        format!(
            r#","usage":{{"x":1{}{}{}}}"#,
            campo(a, "input_tokens"),
            campo(a, "cache_creation_input_tokens"),
            campo(a, "cache_read_input_tokens")
        )
    } else {
        String::new()
    };
    let tipo = if a.chance(88) { "assistant" } else { "user" };
    format!(r#"{{"type":"{tipo}","message":{{{modelo}"id":"m"{usage}}}}}"#).into_bytes()
}

fn linea_otra(a: &mut Azar) -> Vec<u8> {
    match a.hasta(9) {
        0 => b"".to_vec(),
        1 => b"{\"type\":\"user\",\"message\":{\"content\":\"/model opus[1m]\"}}".to_vec(),
        2 => b"{\"type\":\"user\",\"message\":{\"content\":\"hola\"}}".to_vec(),
        3 => b"basura sin json".to_vec(),
        4 => b"{\"type\":\"assistant\",\"message\":{\"usage\":".to_vec(),
        5 => format!("{{\"a\" : \"model\"  :   \"{}\"}}", a.elegir(MODELOS)).into_bytes(),
        6 => vec![0xFF, 0xFE, b'x', 0xC3, b'\n', 0x80],
        7 => "{\"texto\":\"ñandú 🙂 [1M]\"}".as_bytes().to_vec(),
        _ => b"\"model\":\"\"".to_vec(),
    }
}

fn transcript_azar(a: &mut Azar) -> Vec<u8> {
    let mut f: Vec<u8> = Vec::new();
    let grande = a.chance(45);
    let linea = |a: &mut Azar, f: &mut Vec<u8>| {
        let l = if a.chance(55) {
            linea_asistente(a)
        } else {
            linea_otra(a)
        };
        f.extend_from_slice(&l);
        f.push(if a.chance(8) { b'\r' } else { b'\n' });
        if f.last() == Some(&b'\r') {
            f.push(b'\n');
        }
    };
    for _ in 0..a.hasta(6) {
        linea(a, &mut f);
    }
    if grande {
        // Relleno que empuja la cola lejos de la cabeza (más de dos ventanas de 64 KB).
        let tam = 130_000 + a.hasta(40_000);
        let mut relleno = 0;
        while relleno < tam {
            let mut l = br#"{"type":"user","message":{"content":""#.to_vec();
            l.extend(std::iter::repeat_n(b'x', 900));
            l.extend_from_slice(b"\"}}\n");
            relleno += l.len();
            f.extend_from_slice(&l);
        }
        // Un corte a mitad de carácter multibyte justo antes de la cola.
        if a.chance(30) {
            f.extend_from_slice("ñ".as_bytes());
            f.push(b'\n');
        }
    }
    for _ in 0..a.hasta(6) {
        linea(a, &mut f);
    }
    // A veces el fichero acaba sin salto de línea y a mitad de una línea.
    if a.chance(20) {
        f.extend_from_slice(b"{\"type\":\"assistant\",\"mess");
    }
    f
}

/// Solo Windows: el oráculo congelado lo grabó Node en Windows, donde el tamaño de una CARPETA es 0;
/// en Unix es el del directorio y la estimación por tamaño de los casos «la ruta es una carpeta» da
/// otra cifra (Rust sigue a Node en cada plataforma). Su oráculo de Linux y macOS no llegó a grabarse
/// y ya no se puede sin Node (D-721): fuera de Windows la prueba no se compila.
#[cfg(windows)]
#[test]
fn lectura_de_transcripts_igual_que_node() {
    let mut a = Azar::new(0x7A25_1E00);
    let raiz = dir_temporal("higiene-lectura");
    let mut casos = Vec::new();
    for i in 0..500 {
        let ruta = raiz.join(format!("t{i}.jsonl"));
        let ruta_s = match a.hasta(20) {
            0 => raiz.join("no-existe.jsonl"),
            1 => raiz.clone(), // una carpeta
            _ => {
                std::fs::write(&ruta, transcript_azar(&mut a)).unwrap();
                ruta
            }
        };
        let modelo = if a.chance(40) {
            Some(a.elegir(MODELOS).to_string())
        } else {
            None
        };
        let entorno = entorno_azar(&mut a, &["ENGRAM_CONTEXT_WINDOW_TOKENS"]);
        casos.push((ruta_s, modelo, entorno));
    }
    let nodo = evaluar_modulo_en(
        ORACULO,
        "src/session-hygiene.js",
        "return { modelo: m.detectTranscriptModel(caso.ruta), ventana: m.resolveContextWindow({ transcriptPath: caso.ruta, model: caso.modelo, env: caso.env }), \
         real: m.realTranscriptTokens(caso.ruta), est: m.estimateTranscriptTokens(caso.ruta) };",
        &lista(casos.iter().map(|(r, m, e)| {
            obj(vec![
                ("ruta", t(r.to_str().unwrap())),
                ("modelo", opcion_t(m.as_deref())),
                ("env", env_a_valor(e)),
            ])
        })),
        &raiz,
        false,
    );
    let nodo = nodo.como_lista().unwrap();
    let (mut con_modelo, mut con_real, mut con_1m) = (0, 0, 0);
    let mut no_comparables = 0;
    for ((ruta, modelo, env), esperado) in casos.iter().zip(nodo.iter()) {
        let Some(env) = a_rust(env) else {
            no_comparables += 1;
            continue;
        };
        let detectado = detectar_modelo(ruta);
        let ventana = resolver_ventana(Some(ruta), modelo.as_deref(), &Config::desde_pares(env));
        let real = tokens_reales(ruta);
        let est = engram_motor::hooks::higiene::tokens_estimados(ruta);
        if detectado.is_some() {
            con_modelo += 1;
        }
        if real.is_some() {
            con_real += 1;
        }
        if ventana == 1_000_000.0 {
            con_1m += 1;
        }
        let propio = obj(vec![
            ("modelo", opcion_t(detectado.as_deref())),
            ("ventana", n(ventana)),
            ("real", opcion_n(real)),
            ("est", opcion_n(est)),
        ]);
        if let Some(d) = primera_diferencia(&propio, esperado) {
            panic!("{}: {d}", ruta.display());
        }
    }
    assert!(no_comparables >= 1, "D-731 sin ejercer");
    assert!(
        con_modelo > 150 && con_real > 150 && con_1m > 40,
        "{con_modelo}/{con_real}/{con_1m}"
    );
    let _ = std::fs::remove_dir_all(&raiz);
}

fn contexto(env: &[(String, String)], tmp: &Path) -> Contexto {
    let mut pares: Vec<(String, String)> = vec![
        ("TEMP".into(), tmp.to_string_lossy().into_owned()),
        ("TMP".into(), tmp.to_string_lossy().into_owned()),
        ("TMPDIR".into(), tmp.to_string_lossy().into_owned()),
    ];
    pares.extend(env.iter().cloned());
    Contexto::nuevo(Config::desde_pares(pares), Rutas::desde_raiz(tmp))
}

#[test]
fn comprobacion_completa_igual_que_node() {
    let mut a = Azar::new(0xC0DE_41E0);
    let raiz = dir_temporal("higiene-comprobar");
    let sesiones = ["s1", "s2", "ñ:x", ""];
    let mut casos = Vec::new();
    for i in 0..400 {
        let ruta = raiz.join(format!("t{i}.jsonl"));
        std::fs::write(&ruta, transcript_azar(&mut a)).unwrap();
        // Umbrales bajos para que los transcripts de pocos KB crucen los dos niveles.
        let mut env: Vec<(String, String)> = Vec::new();
        if a.chance(90) {
            env.push(("ENGRAM_SESSION_HYGIENE".into(), "1".into()));
        } else {
            env.push(("ENGRAM_SESSION_HYGIENE".into(), "0".into()));
        }
        if a.chance(80) {
            env.push((
                "ENGRAM_HYGIENE_WARN_TOKENS".into(),
                format!("{}", 50 + a.hasta(30_000)),
            ));
            env.push((
                "ENGRAM_HYGIENE_ALERT_TOKENS".into(),
                format!("{}", 30_000 + a.hasta(60_000)),
            ));
        }
        if a.chance(15) {
            env.push((
                "ENGRAM_CONTEXT_WINDOW_TOKENS".into(),
                format!("{}", 1000 + a.hasta(100_000)),
            ));
        }
        let sesion = a.elegir(&sesiones).to_string();
        let ruta_usada = if a.chance(5) {
            raiz.join("no-existe.jsonl")
        } else {
            ruta
        };
        casos.push((ruta_usada, sesion, env));
    }
    let nodo = evaluar_modulo_en(
        ORACULO,
        "src/session-hygiene.js",
        "const fs = require('fs'); const os = require('os'); const path = require('path'); \
         const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'hyg-nodo-')); \
         const llamar = () => { const r = m.checkHygiene({ transcriptPath: caso.ruta, sessionId: caso.sesion, env: caso.env, tmpdir: tmp }); \
           if (r.event) delete r.event.ts; return r; }; \
         const primera = llamar(); const segunda = llamar(); \
         fs.rmSync(tmp, { recursive: true, force: true }); \
         return { primera, segunda };",
        &lista(casos.iter().map(|(r, s, e)| {
            obj(vec![
                ("ruta", t(r.to_str().unwrap())),
                ("sesion", t(s)),
                ("env", env_a_valor(e)),
            ])
        })),
        &raiz,
        false,
    );
    let nodo = en_rust(nodo);
    let nodo = nodo.como_lista().unwrap();
    let (mut con_aviso, mut con_alto) = (0, 0);
    let mut no_comparables = 0;
    for (i, ((ruta, sesion, env), esperado)) in casos.iter().zip(nodo.iter()).enumerate() {
        let Some(env) = a_rust(env) else {
            no_comparables += 1;
            continue;
        };
        let env = &env;
        let tmp = raiz.join(format!("cerrojos{i}"));
        std::fs::create_dir_all(&tmp).unwrap();
        let ctx = contexto(env, &tmp);
        let llamar = || {
            let r = comprobar(&ctx, Some(ruta), Some(sesion));
            let evento = match r.evento {
                Some(Valor::Objeto(o)) => {
                    // `ts` lleva la hora de cada lado: se retira como en el lado de Node.
                    let pares: Vec<(String, Valor)> = o
                        .iter()
                        .filter(|(k, _)| *k != "ts")
                        .map(|(k, v)| (k.to_string(), v.clone()))
                        .collect();
                    Valor::Objeto(Objeto::desde_pares(pares))
                }
                _ => Valor::Nulo,
            };
            obj(vec![
                ("notice", r.aviso.as_deref().map_or(Valor::Nulo, t)),
                ("event", evento),
            ])
        };
        let primera = llamar();
        if primera.campo("notice").is_some_and(|v| !v.es_nulo()) {
            con_aviso += 1;
            if primera
                .campo("event")
                .and_then(|e| e.campo("level"))
                .and_then(Valor::como_texto)
                == Some("alert")
            {
                con_alto += 1;
            }
        }
        let propio = obj(vec![("primera", primera), ("segunda", llamar())]);
        if let Some(d) = primera_diferencia(&propio, esperado) {
            panic!("caso {i} ({}): {d}", ruta.display());
        }
    }
    assert!(no_comparables >= 1, "D-731 sin ejercer");
    assert!(con_aviso > 80 && con_alto > 20, "{con_aviso}/{con_alto}");
    let _ = std::fs::remove_dir_all(&raiz);
}
