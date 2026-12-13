#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de `json` contra `JSON.parse`/`JSON.stringify` de Node.
//!
//! 20.000 documentos válidos generados al azar (semilla fija): para cada uno,
//! `escribir(leer(doc))` debe ser igual byte a byte a `JSON.stringify(JSON.parse(doc))`.
//! Más 2.000 mutantes (casi todos inválidos): Rust y Node deben coincidir en aceptar
//! o rechazar, y ningún documento válido puede ser rechazado por Rust.
//!
//! Oráculo CONGELADO: `tests/datos/json_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija). Ya no
//! lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369): se edita a
//! propósito revisando el diff. Plataforma: independiente.

mod comun;

use comun::congelado::{salida, Arg};
use comun::Azar;
use engram_motor::cifra::{hex_codificar, hex_decodificar};
use engram_motor::json::{escribir, leer};

const GUION: &str = r#"
const fs = require('fs');
const lineas = fs.readFileSync(process.argv[1], 'utf8').split('\n');
const salida = [];
for (const h of lineas) {
  const doc = Buffer.from(h, 'hex').toString('utf8');
  try { salida.push(Buffer.from(JSON.stringify(JSON.parse(doc)), 'utf8').toString('hex')); }
  catch (e) { salida.push('ERR'); }
}
process.stdout.write(salida.join('\n'));
"#;

/// Pasa los documentos por Node: `None` si los rechaza, `Some(salida)` si los acepta.
fn por_node(docs: &[String]) -> Vec<Option<String>> {
    let cuerpo: Vec<String> = docs.iter().map(|d| hex_codificar(d.as_bytes())).collect();
    let de_node = salida(
        "json_diferencial_node.json",
        GUION,
        &[Arg::Fichero(&cuerpo.join("\n"))],
    );
    let lineas: Vec<&str> = de_node.split('\n').collect();
    assert_eq!(
        lineas.len(),
        docs.len(),
        "Node devolvió un número distinto de resultados"
    );
    lineas
        .into_iter()
        .map(|l| {
            if l == "ERR" {
                None
            } else {
                Some(String::from_utf8(hex_decodificar(l).unwrap()).unwrap())
            }
        })
        .collect()
}

fn blancos(r: &mut Azar) -> &'static str {
    r.elegir(&["", "", "", " ", "\n", "\t", "\r\n", "  \t "])
}

const ESCALARES_RAROS: [char; 14] = [
    '\u{7f}',
    '\u{80}',
    '\u{a0}',
    '\u{ff}',
    '\u{2028}',
    '\u{2029}',
    '\u{feff}',
    '\u{fffd}',
    '\u{ffff}',
    '\u{10000}',
    '\u{1F600}',
    '\u{10FFFF}',
    '\u{e9}',
    '\u{4e2d}',
];

fn cadena(r: &mut Azar) -> String {
    let mut s = String::from("\"");
    for _ in 0..r.hasta(12) {
        match r.hasta(10) {
            0..=2 => s.push((b'a' + r.hasta(26) as u8) as char),
            3 => s.push(*r.elegir(&[' ', '!', '#', '~', '/', '{', '}', '[', ']', ':', ','])),
            4 => s.push_str(r.elegir(&["\\\"", "\\\\", "\\/", "\\b", "\\f", "\\n", "\\r", "\\t"])),
            5 => s.push_str(&format!("\\u{:04x}", r.hasta(0x20))), // controles escapados
            6 => {
                // BMP escapado, sin sustitutos, mayúsculas o minúsculas al azar.
                let mut u = r.hasta(0xFFFF);
                if (0xD800..0xE000).contains(&u) {
                    u = 0x41;
                }
                if r.chance(50) {
                    s.push_str(&format!("\\u{u:04x}"));
                } else {
                    s.push_str(&format!("\\u{u:04X}"));
                }
            }
            7 => {
                // Astral como pareja de sustitutos escapada.
                let c = 0x10000 + r.hasta(0x100000);
                let v = c - 0x10000;
                s.push_str(&format!(
                    "\\u{:04x}\\u{:04x}",
                    0xD800 + (v >> 10),
                    0xDC00 + (v & 0x3FF)
                ));
            }
            8 => s.push(*r.elegir(&ESCALARES_RAROS)),
            _ => {
                // Escalar crudo de cualquier plano.
                let mut c = r.hasta(0x110000) as u32;
                if (0xD800..0xE000).contains(&c) || c < 0x20 || c == 0x22 || c == 0x5c {
                    c = 0x3b1;
                }
                s.push(char::from_u32(c).unwrap());
            }
        }
    }
    s.push('"');
    s
}

fn numero(r: &mut Azar) -> String {
    const EXTREMOS: [&str; 24] = [
        "0",
        "-0",
        "1e308",
        "1.7976931348623157e308",
        "2.2250738585072014e-308",
        "5e-324",
        "4.9e-324",
        "1e-400",
        "1e400",
        "-1e400",
        "0.1",
        "123456789012345678901234567890",
        "1e21",
        "1e-7",
        "0.000001",
        "100000000000000000000",
        "9007199254740993",
        "0.30000000000000004",
        "4.35",
        "1.005",
        "-0.0",
        "0e5",
        "0.0000001",
        "1E+21",
    ];
    let digitos = |r: &mut Azar, n: usize| -> String {
        (0..n).map(|_| (b'0' + r.hasta(10) as u8) as char).collect()
    };
    let entero = |r: &mut Azar| -> String {
        let n = 1 + r.hasta(24);
        let mut d = digitos(r, n);
        if d.len() > 1 {
            d.replace_range(0..1, &(1 + r.hasta(9)).to_string());
        }
        d
    };
    let mut t = String::new();
    if r.chance(30) {
        return (*r.elegir(&EXTREMOS)).to_string();
    }
    if r.chance(35) {
        t.push('-');
    }
    t.push_str(&entero(r));
    if r.chance(45) {
        t.push('.');
        let n = 1 + r.hasta(20);
        t.push_str(&digitos(r, n));
    }
    if r.chance(35) {
        t.push(*r.elegir(&['e', 'E']));
        match r.hasta(3) {
            0 => t.push('+'),
            1 => t.push('-'),
            _ => {}
        }
        let n = 1 + r.hasta(3);
        t.push_str(&digitos(r, n));
    }
    t
}

fn clave(r: &mut Azar) -> String {
    const POOL: [&str; 18] = [
        "0",
        "1",
        "2",
        "10",
        "9",
        "01",
        "4294967294",
        "4294967295",
        "4294967296",
        "-1",
        "1.5",
        " 1",
        "",
        "a",
        "b",
        "__proto__",
        "constructor",
        "\"1\"",
    ];
    if r.chance(55) {
        let k = r.elegir(&POOL);
        if *k == "\"1\"" {
            return "\"\\\"1\\\"\"".to_string();
        }
        return format!("\"{k}\"");
    }
    cadena(r)
}

fn valor(r: &mut Azar, prof: usize) -> String {
    let tope = if prof >= 5 { 6 } else { 9 };
    match r.hasta(tope) {
        0 => "null".into(),
        1 => (*r.elegir(&["true", "false"])).into(),
        2 | 3 => numero(r),
        4 | 5 => cadena(r),
        6 | 7 => {
            let mut s = format!("[{}", blancos(r));
            for i in 0..r.hasta(5) {
                if i > 0 {
                    s.push_str(&format!("{},{}", blancos(r), blancos(r)));
                }
                s.push_str(&valor(r, prof + 1));
            }
            s.push_str(blancos(r));
            s.push(']');
            s
        }
        _ => {
            let mut s = format!("{{{}", blancos(r));
            for i in 0..r.hasta(7) {
                if i > 0 {
                    s.push_str(&format!("{},{}", blancos(r), blancos(r)));
                }
                s.push_str(&format!(
                    "{}{}:{}{}",
                    clave(r),
                    blancos(r),
                    blancos(r),
                    valor(r, prof + 1)
                ));
            }
            s.push_str(blancos(r));
            s.push('}');
            s
        }
    }
}

fn documento(r: &mut Azar) -> String {
    format!("{}{}{}", blancos(r), valor(r, 0), blancos(r))
}

/// Estropea un documento con una edición al azar (puede, raramente, seguir siendo válido).
fn mutar(r: &mut Azar, doc: &str) -> String {
    let mut cs: Vec<char> = doc.chars().collect();
    let junk = [
        '{', '}', '[', ']', ',', ':', '"', '\'', '\\', '/', '\u{0}', '\u{1f}', '+', '.', 'e', 'x',
        '\u{feff}', '\u{e9}', '0', '-',
    ];
    if cs.is_empty() {
        return "}".into();
    }
    let i = r.hasta(cs.len());
    match r.hasta(6) {
        0 => {
            cs.remove(i);
        }
        1 => cs.insert(i, *r.elegir(&junk)),
        2 => cs[i] = *r.elegir(&junk),
        3 => cs.truncate(i),
        4 => cs.push(*r.elegir(&junk)),
        _ => cs.insert(0, *r.elegir(&junk)),
    }
    cs.into_iter().collect()
}

#[test]
fn veinte_mil_documentos_validos_identicos_a_node() {
    let mut r = Azar::new(0x5EED_0001);
    let docs: Vec<String> = (0..20_000).map(|_| documento(&mut r)).collect();
    let de_node = por_node(&docs);
    let mut diferencias = 0;
    for (doc, esperado) in docs.iter().zip(&de_node) {
        let Some(esperado) = esperado else {
            panic!("Node rechazó un documento que el generador cree válido (fallo del generador): {doc:?}");
        };
        match leer(doc).and_then(|v| escribir(&v)) {
            Ok(propio) if propio == *esperado => {}
            otro => {
                diferencias += 1;
                if diferencias <= 5 {
                    eprintln!(
                        "DIFERENCIA\n doc:   {doc:?}\n node:  {esperado:?}\n rust:  {otro:?}"
                    );
                }
            }
        }
    }
    assert_eq!(diferencias, 0, "documentos con salida distinta de Node");
}

#[test]
fn dos_mil_invalidos_mismo_veredicto_que_node() {
    let mut r = Azar::new(0x5EED_0002);
    let mutantes: Vec<String> = (0..2_000)
        .map(|_| {
            let base = documento(&mut r);
            mutar(&mut r, &base)
        })
        .collect();
    let de_node = por_node(&mutantes);
    let mut invalidos = 0;
    let mut incoherentes = 0;
    for (doc, nodo) in mutantes.iter().zip(&de_node) {
        let rust_acepta = leer(doc).is_ok();
        if nodo.is_none() {
            invalidos += 1;
        }
        if rust_acepta != nodo.is_some() {
            incoherentes += 1;
            if incoherentes <= 5 {
                eprintln!(
                    "VEREDICTO DISTINTO en {doc:?}: node acepta={} rust acepta={rust_acepta}",
                    nodo.is_some()
                );
            }
        }
    }
    // Sanidad: el generador de mutantes debe producir inválidos de verdad.
    assert!(
        invalidos >= 1_500,
        "solo {invalidos} de 2000 mutantes eran inválidos para Node"
    );
    assert_eq!(incoherentes, 0, "Rust y Node difieren en aceptar/rechazar");
}

#[test]
fn invalidos_clasicos_rechazados_por_ambos() {
    let malos: Vec<String> = [
        "",
        " ",
        "{",
        "}",
        "[",
        "]",
        "[1,]",
        "[,1]",
        "{\"a\":1,}",
        "{a:1}",
        "{'a':1}",
        "'a'",
        "01",
        "-01",
        "1.",
        ".5",
        "+1",
        "1e",
        "1e+",
        "0x1F",
        "NaN",
        "Infinity",
        "-Infinity",
        "undefined",
        "tru",
        "nul",
        "True",
        "\"a",
        "\"\\x\"",
        "\"\\u12\"",
        "\"\\uZZZZ\"",
        "\"a\nb\"",
        "\"\t\"",
        "[1 2]",
        "{\"a\" 1}",
        "{\"a\":}",
        "{\"a\":1 \"b\":2}",
        "1 2",
        "[] []",
        "{}x",
        "// x\n1",
        "/* x */ 1",
        "\u{feff}1",
        "\u{a0}1",
        "\u{2028}1",
        "[1]]",
        "{\"a\":1}}",
        "\"\\\"",
        "--1",
        "1..2",
        "1e5e5",
        "[\"a\" \"b\"]",
        "{\"a\"::1}",
        "{\"a\":1,,\"b\":2}",
        "{,}",
        "[,]",
        "nulll",
        "\"\u{0}\"",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let de_node = por_node(&malos);
    for (doc, nodo) in malos.iter().zip(&de_node) {
        assert!(
            nodo.is_none(),
            "Node aceptó {doc:?}: la lista de inválidos está mal"
        );
        assert!(leer(doc).is_err(), "Rust aceptó {doc:?}");
    }
}

#[test]
fn sustituto_suelto_unica_divergencia_documentada() {
    // Node conserva el sustituto (y stringify lo reescribe como \ud800); Rust lo lee como U+FFFD.
    let doc = "[\"\\ud800\",\"\\udc00x\"]".to_string();
    let nodo = por_node(std::slice::from_ref(&doc));
    assert_eq!(nodo[0].as_deref(), Some("[\"\\ud800\",\"\\udc00x\"]"));
    let rust = escribir(&leer(&doc).unwrap()).unwrap();
    assert_eq!(rust, "[\"\u{FFFD}\",\"\u{FFFD}x\"]");
}

/// Refuerzo del formateo de números (el punto más fino del escritor): 50.000 dobles de
/// patron de bits aleatorio (todos los exponentes, subnormales incluidos) contra
/// `String(x)` de Node. Más los desempates exactos a medio camino.
#[test]
fn cincuenta_mil_dobles_aleatorios_como_string_de_node() {
    use engram_motor::json::numero_a_texto;
    let mut r = Azar::new(0x5EED_0003);
    let mut bits: Vec<u64> = (0..50_000).map(|_| r.siguiente()).collect();
    // Medios exactos: enteros + 0,25/0,75 en magnitudes donde el desempate importa.
    for base in [
        660_292_482_029_036u64,
        4_503_599_627_370_495,
        123_456_789_012_345,
    ] {
        for frac in [0.25f64, 0.75, 0.125, 0.5] {
            bits.push((base as f64 + frac).to_bits());
        }
    }
    let valores: Vec<f64> = bits
        .iter()
        .map(|b| f64::from_bits(*b))
        .filter(|v| v.is_finite())
        .collect();
    let cuerpo: Vec<String> = valores
        .iter()
        .map(|v| hex_codificar(&v.to_bits().to_be_bytes()))
        .collect();
    let guion = r#"
const fs = require('fs');
const out = fs.readFileSync(process.argv[1], 'utf8').split('\n').map(h => {
  const v = Buffer.from(h, 'hex').readDoubleBE(0);
  return String(v);
});
process.stdout.write(out.join('\n'));
"#;
    let de_node = salida(
        "json_diferencial_node.json",
        guion,
        &[Arg::Fichero(&cuerpo.join("\n"))],
    );
    let esperados: Vec<&str> = de_node.split('\n').collect();
    assert_eq!(esperados.len(), valores.len());
    let mut diferencias = 0;
    for (v, esperado) in valores.iter().zip(esperados) {
        let propio = numero_a_texto(*v);
        if propio != esperado {
            diferencias += 1;
            if diferencias <= 5 {
                eprintln!("NUMERO {:#x}: node {esperado} rust {propio}", v.to_bits());
            }
        }
    }
    assert_eq!(diferencias, 0);
}
