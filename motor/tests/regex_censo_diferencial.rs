#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Patrones REALES de Engram contra Node.
//!
//! `tests/datos/regex_censo.json` recoge TODOS los patrones de `src/` y `bin/` (literales,
//! los armados con `new RegExp` y los valores de `matcher` de los taps del genoma), con
//! su origen y bandera. Para cada uno se generan entradas (frases realistas, fragmentos
//! del propio patron combinados al azar, mutaciones) y se compara con Node: primera
//! coincidencia, todas las coincidencias, `replace` con y sin `g` y `split`.
//! Semilla fija: el resultado es reproducible.
//!
//! Oráculo CONGELADO: `tests/datos/regex_censo_diferencial_node.json`, grabado el 2026-12-10 con `congelar_llamadas.mjs`
//! (Node 24) a partir de las entradas de esta misma prueba (semilla fija; el censo viene de `regex_censo.json`). Ya no lanza `node`; tras borrarlo el
//! JSON se mantiene como los vectores del instalador (D-369): se edita a propósito revisando el diff.
//! Plataforma: independiente.

mod comun;
mod regex_comun;

/// El oráculo congelado de este binario (ver la cabecera).
const ORACULO: &str = "regex_censo_diferencial_node.json";

use comun::Azar;
use engram_motor::error::ErrorRegex;
use engram_motor::json::{leer, Valor};
use engram_motor::regex::Regex;
use regex_comun::{diferencial, diferencial_por_lotes, Caso};

/// Patrones del censo que el motor NO soporta, con la razon. Hoy ninguno: el censo entero
/// (155 patrones, incluidos el retroceso de `bin/locomo.js` y las anticipaciones de
/// `src/sanitize.js` y `bin/boot-cost.js`) compila. Si un dia aparece uno nuevo sin
/// soporte, debe anotarse AQUI para que la prueba lo reconozca y no pase en silencio.
const NO_SOPORTADOS_DEL_CENSO: [&str; 0] = [];

/// Textos realistas: el vocabulario de los hooks, del genoma, de los ficheros de
/// configuracion y de los bloques que el saneador y el instalador manejan.
const CORPUS: &[&str] = &[
    "",
    " ",
    "\n",
    "Hola, esto es una frase normal. Y otra? Si! Bueno… vale.",
    "La causa raíz del fallo era el orden de carga; el problema era que no estaba documentado.",
    "Ojo: cuidado con la trampa. Resulta que en realidad era otra cosa, sorpresa. Curiosamente funciona.",
    "Nunca más vuelvas a tocar eso. No se te ocurra. Te equivocas: no era eso, eso no es así, estás mal.",
    "El truco es borrar la caché; había que reiniciar. Un workaround y un gotcha de manual.",
    "Descartado y decidido: queda en pausa. No está documentado; la documentación miente, está obsoleta.",
    "Antipatrón: la lección aprendida. Aprendizaje: la lección transversal. Lección transversal.",
    "Retomar la migración la próxima sesión. Retomas la tarea donde quedamos. Continuar mañana.",
    "PENDIENTE de publicar. Siguiente paso: firmar. Falta por cerrar y faltan que hacer. Sin publicar.",
    "Sesión cerrada. Quedamos en revisar. Estado: bien. Decisiones importantes: ninguna. Resumen de la sesión.",
    "Mañana a las 10:30 revisamos; hoy 9h15. El 15 de enero de 2027 y 2027-01-15 y lunes, sábado.",
    "ENGRAM_WAKE = 1 # comentario\n  ENGRAM_X=hola mundo  \nOTRA=2\nlower=3\n# ── Ajustado desde el panel (2026-11-28) ── \n",
    "# ── Ajustado desde el panel (2027-01-02 10:00) ──",
    "---\r\nname: agente\r\ndescription: algo\r\n---\r\ncuerpo del agente\r\nmas lineas\r\n",
    "\u{feff}---\ndescription: con bom\n---\ncuerpo",
    "---\nclave: valor\n---\n",
    "linea uno\r\nlinea dos\nlinea tres\r\n\r\nfin",
    "C:\\Users\\Alguien\\proyecto\\src\\db.js:123 y ./bin/x.js#L4 o ../a/b-c.d.ts:7:9 y /usr/bin/node",
    "ver src/Engram.js:42, `bin/doctor.js` y [enlace](docs/guia_uso.md#anclas) o file.tar.gz",
    "antigravity antigravity-pro Antigravity-2 antigravity- otra",
    "mcp__engram__recall mcp__engram__correct mcp__engram__forget Read Grep rate_limit compact",
    "<parameter name=\"lesson\">una lección con texto</parameter><parameter name=\"evidence\">prueba</parameter>",
    "texto real</lesson><parameter name=\"topic\">t</parameter>cola",
    "<parameter  name=\"sector\" >x</evidence> y <parameter name=\"project_scope\">p<parameter name=\"trigger\">z",
    "<parameter name=\"otro\">no es campo real</parameter></table> <data>x</data>",
    "<!-- SUGO-ENGRAM:START · generado, no edites -->\ncontenido\n<!-- SUGO-ENGRAM:END -->\nresto",
    "antes <!-- MIURA-RECALL:START -->viejo<!-- MIURA-RECALL:END --> despues",
    "import x from 'node:net'; const { y } = require('node:child_process'); from \"node:https\" require ( 'node:http' )",
    "import z from 'node-llama-cpp'; const a = require('node:net');",
    "{\"type\":\"assistant\",\"model\": \"claude-opus-4\",\"x\":1} \"model\" : \"otro-modelo\"",
    ".bak-2026-11-28T10-11-12-345Z .bak-2026-11-28 x.bak-2026-11-28T10-11-12-345Z",
    "1234567 12 1234 123456789 1,234,567.89 4 12 123",
    "memoria-handoff otro-handoff handoff-no HANDOFF",
    "Éxito: ÁÉÍÓÚ áéíóú ñandú Ñandú ÜBER über ß STRASSE straße İstanbul ıi ſ K k",
    "nombre_con-guiones.y.puntos [a] (b) {c} $d ^e |f \\g *h +i ?j",
    "a1_B2 ñ 日本語 emoji-free\ttab\u{b}vt\u{c}ff\u{a0}nbsp\u{2028}ls\u{3000}x",
    "(retomar) continuar al volver siguiente sesión próxima sesión la próxima sesión",
    "  Retomar la tarea",
    "retomas esto  ",
    "causa    raíz root\tcause CAUSA RAÍZ Root Cause",
    "el   problema   estaba   documentado el fallo venía de lejos el bug era feo el error estaba ahí",
    "no\tvuelvas a hacerlo; nunca   más; no vuelva a",
    "te has equivocado, te equivoca, estás mal, estas mal, estáis mal",
    "doc miente, documentación stale, doc obsoleta, documentacion obsoleta, doc stale",
    "{\"a\":\"b\"}\n[]\n{}\n",
    // Valores cortos que se comparan ENTEROS (patrones anclados con ^...$): versiones,
    // duraciones, fechas, nombres de paquete, identificadores de hardware, etc.
    "mira https://example.org/a/b?x=1&y=(2) y http://x.y/z\"w' <https://a.b/c>",
    "Windows release 10.5 y Release  11.2 ok",
    "gpt-4o",
    "o3-mini",
    "GPT5",
    "1.2.3",
    "v1.2.3",
    "10.20.30-beta.1",
    "1.2.3+build.5",
    "latest",
    "refs/tags/v4.22.0^{}",
    "abc123\trefs/tags/v1.2.3",
    "10d",
    "7",
    "2026-11-28",
    "-5",
    "3,5",
    ".5",
    "1.5",
    "off",
    "0",
    "OFF",
    "turn:",
    "Turns: 3",
    "agy",
    "agy.exe",
    "agy.cmd",
    "antigravity",
    "antigravity-pro",
    "Antigravity-2",
    "ENGRAM_X = 1",
    "ENGRAM_WAKE=on  ",
    "MIURA_RECALL_FOO=1",
    "MIURA_X = y",
    "  CLAVE_UNO = valor # nota",
    "miura-telemetry-2026.json",
    "Intel(R) UHD Graphics",
    "Intel(R) Arc(TM) Graphics",
    "Intel Arc(TM) A770 Graphics",
    "Arc A770",
    "ARC(TM) B580",
    "AMD Radeon(TM) Graphics",
    "AMD Radeon 780M",
    "Radeon Vega 8 Graphics",
    "PCI\\VEN_10DE&DEV_2204",
    "anthropic.claude-code-2.1.3-win32-x64",
    "@scope/pkg-name",
    "pkg_name",
    "~tilde/pkg",
    "HTTP 404 y HTTP 500",
    "3:45 pm on 8 May, 2023",
    "12:05 AM on 31 December 2024",
    ".123Z",
    "2026-11-28T10:11:12.123Z",
    ".bak-2026-11-28T10-11-12-345Z",
    "/bin/hook-stop.js",
    "node_modules/sugo-labs-engram/bin/hook-user-prompt.js",
    "C:\\x\\miura-recall\\bin\\hook-stop.js",
    "hook-session-start.js",
    "texto\nCorpus: abc123\notro",
    "linea\n\t Corpus:  X9  ",
];

/// Fragmentos literales de un patron (letras y signos), base para armar entradas que casen.
fn fragmentos(patron: &str) -> Vec<String> {
    let mut salida = Vec::new();
    let mut actual = String::new();
    let mut escapado = false;
    for c in patron.chars() {
        if escapado {
            escapado = false;
            match c {
                'n' => salida.push("\n".to_string()),
                'r' => salida.push("\r".to_string()),
                't' => salida.push("\t".to_string()),
                's' => salida.push(" ".to_string()),
                'd' => salida.push("7".to_string()),
                'w' => salida.push("w".to_string()),
                _ if !c.is_alphanumeric() => actual.push(c),
                _ => {}
            }
            continue;
        }
        if c == '\\' {
            escapado = true;
            continue;
        }
        if c.is_alphanumeric()
            || c == '_'
            || c == '-'
            || c == '<'
            || c == '>'
            || c == '"'
            || c == ':'
            || c == ' '
            || c == '='
            || c == '#'
            || c == '/'
            || c == '.'
        {
            actual.push(c);
        } else {
            if actual.chars().count() >= 1 {
                salida.push(std::mem::take(&mut actual));
            }
            if !matches!(
                c,
                '(' | ')' | '[' | ']' | '{' | '}' | '*' | '+' | '?' | '|' | '^' | '$'
            ) {
                salida.push(c.to_string());
            }
        }
    }
    if !actual.is_empty() {
        salida.push(actual);
    }
    salida.retain(|f| !f.is_empty());
    salida
}

const SEPARADORES: [&str; 10] = [" ", "", "\n", "\t", "  ", "\r\n", ".", ",", "-", "\u{a0}"];
const RUIDO: [&str; 12] = ["x", "Z", "é", "Ñ", "9", "_", "'", "\"", "/", "\\", "ß", "İ"];

fn entradas(patron: &str, azar: &mut Azar) -> Vec<String> {
    let mut textos: Vec<String> = CORPUS.iter().map(|s| s.to_string()).collect();
    let frags = fragmentos(patron);
    if !frags.is_empty() {
        for _ in 0..60 {
            let mut t = String::new();
            for _ in 0..(1 + azar.hasta(5)) {
                t.push_str(azar.elegir(&SEPARADORES));
                let f = azar.elegir(&frags);
                match azar.hasta(4) {
                    0 => t.push_str(&f.to_uppercase()),
                    1 => t.push_str(&f.to_lowercase()),
                    _ => t.push_str(f),
                }
                if azar.chance(30) {
                    t.push_str(azar.elegir(&RUIDO));
                }
            }
            t.push_str(azar.elegir(&SEPARADORES));
            textos.push(t);
        }
    }
    // Mutaciones de frases del corpus: borrar, duplicar, cambiar de caja, intercambiar.
    for _ in 0..40 {
        let base: Vec<char> = azar.elegir(CORPUS).chars().collect();
        if base.is_empty() {
            continue;
        }
        let mut v = base.clone();
        for _ in 0..(1 + azar.hasta(3)) {
            let i = azar.hasta(v.len().max(1));
            match azar.hasta(4) {
                0 if !v.is_empty() => {
                    v.remove(i);
                }
                1 if !v.is_empty() => {
                    let c = v[i];
                    v.insert(i, c);
                }
                2 if !v.is_empty() => {
                    let c = v[i];
                    v[i] = if c.is_lowercase() {
                        c.to_uppercase().next().unwrap_or(c)
                    } else {
                        c.to_lowercase().next().unwrap_or(c)
                    };
                }
                _ if v.len() > 1 => {
                    let j = azar.hasta(v.len());
                    v.swap(i, j);
                }
                _ => {}
            }
        }
        textos.push(v.into_iter().collect());
    }
    // Un texto largo (unos 8 KB) para el peor caso de pasos y de rendimiento.
    let mut largo = String::new();
    while largo.len() < 8000 {
        largo.push_str(azar.elegir(CORPUS));
        largo.push('\n');
    }
    textos.push(largo);
    textos
}

const PLANTILLAS: [&str; 3] = ["<$&>", "[$1|$2|$3]", "$`|$'|$$|$0|$9|$10"];

fn cargar_censo() -> Vec<(String, String, String, String)> {
    let ruta =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/datos/regex_censo.json");
    let doc = leer(&std::fs::read_to_string(ruta).unwrap()).unwrap();
    doc.como_lista()
        .unwrap()
        .iter()
        .map(|e| {
            let c = |k: &str| e.campo(k).and_then(Valor::como_texto).unwrap().to_string();
            (c("origen"), c("patron"), c("banderas"), c("uso"))
        })
        .collect()
}

#[test]
fn todos_los_patrones_del_censo_coinciden_con_node() {
    let censo = cargar_censo();
    assert!(censo.len() >= 150, "censo incompleto: {}", censo.len());
    let mut azar = Azar::new(0xE16_2026);
    let casos: Vec<Caso> = censo
        .iter()
        .map(|(origen, patron, banderas, _uso)| Caso {
            origen: origen.clone(),
            patron: patron.clone(),
            banderas: banderas.clone(),
            textos: entradas(patron, &mut azar),
            plantillas: PLANTILLAS.iter().map(|s| s.to_string()).collect(),
        })
        .collect();
    let informe = diferencial_por_lotes(ORACULO, &casos, 40);
    println!(
        "censo: {} patrones, {} comparaciones, {} de {} textos con coincidencia, {} no soportados",
        informe.casos,
        informe.comparaciones,
        informe.textos_con_coincidencia,
        informe.textos,
        informe.no_soportados.len()
    );
    assert!(
        informe.diferencias.is_empty(),
        "{} diferencias con Node, p. ej.:\n{}",
        informe.diferencias.len(),
        informe
            .diferencias
            .iter()
            .take(6)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    // Los no soportados deben ser exactamente los declarados en la lista explicita.
    let obtenidos: Vec<&str> = informe
        .no_soportados
        .iter()
        .map(|s| s.split(": ").next().unwrap_or(""))
        .collect();
    assert_eq!(
        obtenidos.len(),
        NO_SOPORTADOS_DEL_CENSO.len(),
        "no soportados inesperados: {:?}",
        informe.no_soportados
    );
    for esperado in NO_SOPORTADOS_DEL_CENSO {
        assert!(obtenidos.iter().any(|o| o.contains(esperado)), "{esperado}");
    }
}

/// Cobertura: cada patron del censo debe haber coincidido con al menos un texto; si no,
/// la prueba anterior no demostraria nada sobre el.
#[test]
fn cada_patron_del_censo_tiene_algun_texto_que_casa() {
    let censo = cargar_censo();
    let mut azar = Azar::new(0xE16_2026);
    let mut sin_cobertura = Vec::new();
    let mut peor: (u64, String) = (0, String::new());
    for (origen, patron, banderas, _uso) in &censo {
        let r = Regex::nueva(patron, banderas).unwrap();
        let mut casos = 0;
        for t in entradas(patron, &mut azar) {
            let (m, pasos) = r.buscar_medido(&t, 0).unwrap();
            if m.is_some() {
                casos += 1;
            }
            // Todas las coincidencias sobre el texto largo tambien cuentan para el peor caso.
            if t.len() > 7000 {
                for m in r.todas(&t).unwrap() {
                    let (_, p) = r.buscar_medido(&t, m.inicio()).unwrap();
                    if p > peor.0 {
                        peor = (p, format!("{origen} /{patron}/{banderas} (todas, 8 KB)"));
                    }
                }
            }
            if pasos > peor.0 {
                peor = (pasos, format!("{origen} /{patron}/{banderas}"));
            }
        }
        if casos == 0 {
            sin_cobertura.push(format!("{origen} /{patron}/{banderas}"));
        }
    }
    println!("peor patron real: {} pasos en {}", peor.0, peor.1);
    assert!(
        sin_cobertura.is_empty(),
        "patrones sin ningun texto que case:\n{}",
        sin_cobertura.join("\n")
    );
    // Holgura minima frente al tope por defecto: el peor real debe quedar muy por debajo.
    assert!(peor.0 < engram_motor::regex::LIMITE_PASOS_PREDETERMINADO / 20);
}

/// Sintaxis valida en JavaScript que el motor se niega a ejecutar a proposito: Node la
/// acepta y el motor responde `NoSoportado` (jamas un resultado distinto en silencio).
const NO_SOPORTADOS: [&str; 14] = [
    r"(a)\1",
    r"(?<n>a)\k<n>",
    r"(?<n>a)",
    r"\p{L}",
    r"\P{Lu}",
    r"(?=a)*",
    r"(?<=(a))b",
    r"(?<!(a))b",
    r"a\01",
    r"\ud83d\ude00",
    r"\ud800",
    r"(?:a{1000}){1000}",
    r"\k",
    r"a{4000000000}",
];

#[test]
fn lo_no_soportado_da_error_tipado_y_node_si_lo_acepta() {
    for p in NO_SOPORTADOS {
        let r = Regex::nueva(p, "");
        assert!(
            matches!(r, Err(ErrorRegex::NoSoportado { .. })),
            "{p} debia ser NoSoportado y fue {r:?}"
        );
    }
    for b in ["s", "u", "y", "d", "v", "gs", "iu"] {
        assert!(
            matches!(Regex::nueva("a", b), Err(ErrorRegex::NoSoportado { .. })),
            "bandera {b}"
        );
    }
    // Node los acepta (salvo los que son error de sintaxis en JavaScript por su tamano).
    let casos: Vec<Caso> = NO_SOPORTADOS
        .iter()
        .map(|p| Caso {
            origen: "no-soportado".into(),
            patron: p.to_string(),
            banderas: String::new(),
            textos: vec!["aa".into()],
            plantillas: vec![],
        })
        .collect();
    let informe = diferencial(ORACULO, &casos);
    assert!(informe.diferencias.is_empty(), "{:?}", informe.diferencias);
    // Cada uno o es no soportado (Node lo acepta) o lo rechazan ambos.
    assert_eq!(
        informe.no_soportados.len() + informe.rechazados_por_ambos,
        NO_SOPORTADOS.len()
    );
}

/// Medida ORIENTATIVA de velocidad frente a Node (el tiempo de Node es el CONGELADO, medido al grabar) con los patrones de `src/demand-probe.js`
/// (los mas densos del censo): mismos textos y mismas vueltas en ambos lados. No afirma una
/// razon (depende de la maquina); solo comprueba que el motor termina con holgura y deja
/// las cifras en la salida (`--nocapture`) para el informe.
#[test]
fn velocidad_orientativa_frente_a_node_con_los_patrones_de_demand_probe() {
    const GUION: &str = r#"
const fs = require('fs');
const d = JSON.parse(fs.readFileSync(process.argv[1], 'utf8'));
const res = d.patrones.map((p) => new RegExp(p.p, p.f));
let aciertos = 0;
const t0 = process.hrtime.bigint();
for (let v = 0; v < d.vueltas; v++)
  for (const t of d.textos) for (const r of res) if (r.test(t)) aciertos++;
process.stdout.write(JSON.stringify({ ms: Number(process.hrtime.bigint() - t0) / 1e6, aciertos }));
"#;
    let censo = cargar_censo();
    let patrones: Vec<(String, String)> = censo
        .iter()
        .filter(|(o, ..)| o.contains("src/demand-probe.js"))
        .map(|(_, p, b, _)| (p.clone(), b.clone()))
        .collect();
    assert!(patrones.len() >= 13);
    let mut azar = Azar::new(7);
    let textos: Vec<String> = (0..200)
        .map(|_| {
            let mut t = String::new();
            while t.len() < 2000 {
                t.push_str(azar.elegir(CORPUS));
                t.push(' ');
            }
            t
        })
        .collect();
    let vueltas = 20u64;
    let entrada = {
        use engram_motor::json::{escribir, Objeto};
        let mut o = Objeto::new();
        o.insertar("vueltas", Valor::Numero(vueltas as f64));
        o.insertar(
            "textos",
            Valor::Lista(textos.iter().map(|t| Valor::Texto(t.clone())).collect()),
        );
        let lista = patrones
            .iter()
            .map(|(p, f)| {
                let mut x = Objeto::new();
                x.insertar("p", Valor::Texto(p.clone()));
                x.insertar("f", Valor::Texto(f.clone()));
                Valor::Objeto(x)
            })
            .collect();
        o.insertar("patrones", Valor::Lista(lista));
        escribir(&Valor::Objeto(o)).unwrap()
    };
    let de_node =
        comun::congelado::salida(ORACULO, GUION, &[comun::congelado::Arg::Fichero(&entrada)]);
    let node = leer(&de_node).unwrap();
    let ms_node = node.campo("ms").and_then(Valor::como_numero).unwrap();
    let aciertos_node = node.campo("aciertos").and_then(Valor::como_numero).unwrap() as u64;

    let regexes: Vec<Regex> = patrones
        .iter()
        .map(|(p, f)| Regex::nueva(p, f).unwrap())
        .collect();
    let inicio = std::time::Instant::now();
    let mut aciertos = 0u64;
    for _ in 0..vueltas {
        for t in &textos {
            for r in &regexes {
                if r.coincide(t).unwrap() {
                    aciertos += 1;
                }
            }
        }
    }
    let ms_motor = inicio.elapsed().as_secs_f64() * 1000.0;
    println!(
        "demand-probe ({} patrones x {} textos de 2 KB x {} vueltas): node {:.0} ms, motor {:.0} ms (x{:.1})",
        patrones.len(),
        textos.len(),
        vueltas,
        ms_node,
        ms_motor,
        ms_motor / ms_node
    );
    assert_eq!(aciertos, aciertos_node, "mismos aciertos que Node");
    assert!(ms_motor < 20_000.0, "el motor tarda demasiado");
}
