#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de `compat_js` contra el propio JavaScript de Node: `trim`,
//! `Number()`, `String()` de valores JSON, veracidad y `toISOString`. Cada pieza recibe
//! una batería fija de esquinas más miles de casos al azar con semilla fija. Puente
//! temporal: depende de `node` (etapa 5); los casos fijos quedan además como pruebas
//! unitarias dentro de cada módulo.

mod comun;

use comun::congelado::{salida, Arg};
use comun::Azar;
use engram_motor::compat_js::{
    a_cadena_js, a_fijo_js, cortar_utf16, es_verdadero_js, iso_desde_ms, longitud_utf16,
    ms_desde_iso, numero_js, recortar_js, redondear_js,
};
use engram_motor::json::{escribir, leer, numero_a_texto, Valor};

/// Guion común: lee un JSON `{ operacion, casos }` de un fichero y responde una lista de textos.
const GUION: &str = r#"
const fs = require('fs');
const { operacion, casos } = JSON.parse(fs.readFileSync(process.argv[1], 'utf8'));
const f = {
  numero: (s) => { const n = Number(s); return Object.is(n, -0) ? '-0' : String(n); },
  cadena: (doc) => String(JSON.parse(doc)),
  verdad: (doc) => JSON.parse(doc) ? '1' : '0',
  fecha: (ms) => new Date(ms).toISOString(),
  recorte: (s) => s.trim(),
  parse: (s) => String(Date.parse(s)),
  fijo: (c) => c[0].toFixed(c[1]),
  redondeo: (x) => String(Math.round(x)),
  longitud: (s) => String(s.length),
  corte_js: (c) => { const r = c[0].slice(c[1], c[2]); return /[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/.test(r) ? "PARTIDO" : r; },
  corte_d6: (c) => { const [s, a, b] = c; if (a >= b) return ""; const alto = (i) => { const k = s.charCodeAt(i); return k >= 0xd800 && k <= 0xdbff; }; const bajo = (i) => { const k = s.charCodeAt(i); return k >= 0xdc00 && k <= 0xdfff; }; let x = Math.min(a, s.length), y = Math.min(b, s.length); if (x > 0 && x < s.length && bajo(x) && alto(x - 1)) x--; if (y > 0 && y < s.length && bajo(y) && alto(y - 1)) y--; return s.slice(x, y); },
}[operacion];
process.stdout.write(JSON.stringify(casos.map(f)));
"#;

/// Las respuestas que Node dio a una operación sobre `casos` (las congeladas).
fn en_node(operacion: &str, casos: Vec<Valor>) -> Vec<String> {
    let mut o = engram_motor::json::Objeto::new();
    o.insertar("operacion", Valor::Texto(operacion.to_string()));
    o.insertar("casos", Valor::Lista(casos));
    let respuesta = salida(
        "compat_js_diferencial_node.json",
        GUION,
        &[Arg::Fichero(&escribir(&Valor::Objeto(o)).unwrap())],
    );
    match leer(&respuesta).unwrap() {
        Valor::Lista(l) => l
            .iter()
            .map(|v| v.como_texto().unwrap().to_string())
            .collect(),
        otro => panic!("respuesta inesperada de Node: {otro:?}"),
    }
}

fn textos(v: &[String]) -> Vec<Valor> {
    v.iter().map(|s| Valor::Texto(s.clone())).collect()
}

/// Cadenas con espacios de todas las clases, signos, prefijos y basura numérica.
fn cadenas_al_azar(az: &mut Azar, n: usize) -> Vec<String> {
    const PIEZAS: [&str; 40] = [
        "", " ", "\t", "\n", "\u{A0}", "\u{FEFF}", "\u{85}", "\u{2028}", "\u{3000}", "\u{200B}",
        "0", "1", "7", "9", "00", "12", "+", "-", ".", "e", "E", "e+", "e-", "x", "0x", "0X", "0b",
        "0o", "a", "F", "_", "Infinity", "inf", "NaN", "1e3", "5.", ".5", "١", "1,5", "\u{1680}",
    ];
    (0..n)
        .map(|_| {
            let k = 1 + az.hasta(5);
            (0..k).map(|_| *az.elegir(&PIEZAS)).collect::<String>()
        })
        .collect()
}

#[test]
fn recorte_como_javascript() {
    let mut az = Azar::new(0x5EED_0001);
    let mut casos = cadenas_al_azar(&mut az, 3000);
    casos.extend(
        [
            "\u{FEFF}",
            "\u{85}x\u{85}",
            "\u{180E}x",
            "\u{2029}\u{202F}y\u{205F}",
        ]
        .map(String::from),
    );
    let esperado = en_node("recorte", textos(&casos));
    for (c, e) in casos.iter().zip(&esperado) {
        assert_eq!(recortar_js(c), e, "trim de {c:?}");
    }
}

#[test]
fn number_como_javascript() {
    let mut az = Azar::new(0x5EED_0002);
    let mut casos = cadenas_al_azar(&mut az, 6000);
    casos.extend(
        [
            "",
            "  ",
            "0",
            "-0",
            "+0",
            "0x1F",
            "0X1f",
            "0b11",
            "0o7",
            "-0x1",
            "0x",
            "1e1000",
            "-1e1000",
            "1e-1000",
            "123456789012345678901234567890",
            "0.1",
            ".1e1",
            "1.e1",
            "Infinity",
            "-Infinity",
            "+Infinity",
            "infinity",
            "0x1fffffffffffff",
            "0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF",
            "9007199254740993",
            "4.9e-324",
            "1.7976931348623157e308",
            "1.7976931348623159e308",
        ]
        .map(String::from),
    );
    let esperado = en_node("numero", textos(&casos));
    for (c, e) in casos.iter().zip(&esperado) {
        let n = numero_js(c);
        let propio = if n == 0.0 && n.is_sign_negative() {
            "-0".to_string()
        } else {
            numero_a_texto(n)
        };
        assert_eq!(&propio, e, "Number({c:?})");
    }
}

/// Documentos JSON con tipos variados (lo que puede traer un `session_id` raro).
fn documentos_al_azar(az: &mut Azar, n: usize) -> Vec<String> {
    const HOJAS: [&str; 18] = [
        "null",
        "true",
        "false",
        "0",
        "-0",
        "1",
        "-7",
        "1.5",
        "1e21",
        "1e-7",
        "123456789012345680000",
        "\"\"",
        "\"s\"",
        "\"ñ😀\"",
        "[]",
        "{}",
        "0.1",
        "5e-324",
    ];
    fn gen(az: &mut Azar, prof: usize) -> String {
        if prof == 0 || az.chance(55) {
            return az.elegir(&HOJAS).to_string();
        }
        if az.chance(60) {
            let k = az.hasta(4);
            let e: Vec<String> = (0..k).map(|_| gen(az, prof - 1)).collect();
            format!("[{}]", e.join(","))
        } else {
            let k = az.hasta(3);
            let e: Vec<String> = (0..k)
                .map(|i| format!("\"k{i}\":{}", gen(az, prof - 1)))
                .collect();
            format!("{{{}}}", e.join(","))
        }
    }
    (0..n).map(|_| gen(az, 3)).collect()
}

#[test]
fn string_y_veracidad_como_javascript() {
    let mut az = Azar::new(0x5EED_0003);
    let casos = documentos_al_azar(&mut az, 4000);
    let cadenas = en_node("cadena", textos(&casos));
    let verdades = en_node("verdad", textos(&casos));
    for ((c, e), v) in casos.iter().zip(&cadenas).zip(&verdades) {
        let valor = leer(c).unwrap();
        assert_eq!(&a_cadena_js(&valor), e, "String({c})");
        assert_eq!(
            if es_verdadero_js(&valor) { "1" } else { "0" },
            v,
            "verdad de {c}"
        );
    }
}

#[test]
fn iso_como_javascript() {
    let mut az = Azar::new(0x5EED_0004);
    let mut casos: Vec<i64> = vec![
        0,
        1,
        -1,
        951_782_400_000,
        1_795_893_862_395,
        -62_167_219_200_000,
        253_402_300_799_999,
        253_402_300_800_000,
        -62_198_755_200_000,
        8_640_000_000_000_000,
        -8_640_000_000_000_000,
    ];
    for _ in 0..5000 {
        let amplitud = *az.elegir(&[
            1_000_000_000_000_i64,
            100_000_000_000_000,
            8_640_000_000_000_000,
        ]);
        let r = (az.siguiente() % (2 * amplitud as u64 + 1)) as i64 - amplitud;
        casos.push(r);
    }
    let esperado = en_node(
        "fecha",
        casos.iter().map(|m| Valor::Numero(*m as f64)).collect(),
    );
    for (ms, e) in casos.iter().zip(&esperado) {
        assert_eq!(&iso_desde_ms(*ms), e, "toISOString de {ms}");
    }
}

/// `Date.parse` de V8 frente a `ms_desde_iso`. Contrato: cuando Rust devuelve un valor es
/// IDÉNTICO al de Node (sin excepciones); cuando devuelve `None` y Node un número, el texto
/// tiene que ser de una de las dos clases que no se reproducen a propósito (fecha con hora
/// y sin zona = hora local; formatos heredados de V8). Las cadenas ISO completas con `Z` o
/// desfase SIEMPRE deben coincidir.
#[test]
fn date_parse_como_javascript() {
    let mut az = Azar::new(0x5EED_0007);
    // Campo de dos dígitos dentro de `lo..=hi`; en los casos «raros» el rango se ensancha y el
    // texto cae en el analizador heredado de V8, que solo se compara cuando Rust acepta.
    let mut raros: Vec<bool> = Vec::new();
    let mut casos: Vec<String> = Vec::new();
    for _ in 0..6000 {
        let raro = az.chance(8);
        raros.push(raro);
        let ext = if raro { 6 } else { 0 };
        let num = |az: &mut Azar, lo: usize, hi: usize| {
            format!("{:02}", lo + az.hasta(hi + ext - lo + 1))
        };
        let anio = *az.elegir(&[
            "2026", "1970", "1999", "2000", "2100", "0001", "9999", "+002026", "-000001",
            "-000000", "+275760", "12345",
        ]);
        let mut s = anio.to_string();
        if az.chance(85) {
            s.push('-');
            s.push_str(&num(&mut az, 1, 12));
            if az.chance(80) {
                s.push('-');
                s.push_str(&num(&mut az, 1, 31));
            }
        }
        if az.chance(80) {
            s.push('T');
            s.push_str(&format!("{}:{}", num(&mut az, 0, 23), num(&mut az, 0, 59)));
            if az.chance(80) {
                s.push_str(&format!(":{}", num(&mut az, 0, 59)));
                if az.chance(60) {
                    s.push('.');
                    s.push_str(
                        &"0123456789"[..1 + az.hasta(9)]
                            .chars()
                            .rev()
                            .collect::<String>(),
                    );
                }
            }
            match az.hasta(6) {
                0..=2 => s.push('Z'),
                3 => s.push_str(&format!("+{}:{}", num(&mut az, 0, 23), num(&mut az, 0, 59))),
                4 => s.push_str(&format!("-{}:{}", num(&mut az, 0, 23), num(&mut az, 0, 59))),
                _ => {}
            }
        }
        if az.chance(5) {
            s.push_str(az.elegir(&[" ", "x", "Z", "z", ".", "\u{A0}"]));
        }
        if az.chance(3) {
            s = s.replace('T', az.elegir(&[" ", "t", "/"]));
        }
        casos.push(s);
    }
    casos.extend(
        [
            "",
            "ayer",
            "5",
            "1700000000000",
            "null",
            "undefined",
            "Mon, 02 Jan 2026 10:00:00 GMT",
            "2026/01/02",
            "2026-11-28T00:00:00.000Z",
        ]
        .map(String::from),
    );
    let esperado = en_node("parse", textos(&casos));
    let mut rust_acepta = 0;
    for (i, (c, e)) in casos.iter().zip(&esperado).enumerate() {
        match ms_desde_iso(c) {
            Some(ms) => {
                rust_acepta += 1;
                assert_eq!(ms.to_string(), *e, "Date.parse de {c:?}");
            }
            None => {
                if e != "NaN" {
                    let local = c.contains('T')
                        && !(c.ends_with('Z')
                            || c[c.find('T').unwrap_or(0)..].contains(['+', '-']));
                    let heredado = c.starts_with("-000000")
                        || !c.starts_with(|ch: char| ch.is_ascii_digit() || ch == '+' || ch == '-')
                        || c.contains(['/', ' ', 't', 'z', '\u{A0}'])
                        || !c.contains('T') && c.len() != 4 && c.len() != 7 && c.len() != 10;
                    assert!(
                        local || heredado || raros.get(i).copied().unwrap_or(false),
                        "Node acepta {c:?} ({e}) y Rust no"
                    );
                }
            }
        }
    }
    assert!(rust_acepta > 500, "pocos casos aceptados: {rust_acepta}");
}

/// Dobles de todas las clases que importan a `toFixed` y `Math.round`: empates exactos
/// (múltiplos de 1/8), decimales «de calle», magnitudes extremas y patrones de bits al azar.
fn dobles_al_azar(az: &mut Azar, n: usize) -> Vec<f64> {
    let mut v: Vec<f64> = vec![
        0.0,
        0.5,
        1.5,
        2.5,
        1.25,
        1.35,
        1.005,
        8.345,
        0.125,
        9.95,
        99.96,
        999.95,
        1e20,
        1e21,
        1.5e21,
        123_456_789_012_345_680_000.0,
        5e-324,
        1.7976931348623157e308,
        0.49999999999999994,
        -0.5,
        -2.5,
        -1.25,
        -0.04,
        0.045,
        4_503_599_627_370_497.5,
    ];
    for _ in 0..n {
        let signo = if az.chance(30) { -1.0 } else { 1.0 };
        let x = match az.hasta(6) {
            0 => az.hasta(4000) as f64 / 8.0,
            1 => az.hasta(200_000) as f64 / 100.0,
            2 => az.hasta(2_000_000) as f64 / 1000.0,
            3 => az.hasta(100_000) as f64 / 16.0,
            4 => az.siguiente() as f64 / 1e9,
            _ => {
                let c = f64::from_bits(az.siguiente());
                if c.is_finite() {
                    c
                } else {
                    1.0
                }
            }
        };
        v.push(signo * x);
    }
    v
}

#[test]
fn to_fixed_como_javascript() {
    let mut az = Azar::new(0x5EED_0011);
    let dobles = dobles_al_azar(&mut az, 6000);
    let casos: Vec<(f64, usize)> = dobles
        .iter()
        .map(|x| (*x, [0usize, 1, 1, 2, 3, 5, 20][az.hasta(7)]))
        .collect();
    let esperado = en_node(
        "fijo",
        casos
            .iter()
            .map(|(x, d)| Valor::Lista(vec![Valor::Numero(*x), Valor::Numero(*d as f64)]))
            .collect(),
    );
    for ((x, d), e) in casos.iter().zip(&esperado) {
        // `-0` se escribe `0` en el JSON que viaja a Node: se compara con el cero positivo.
        let x = if *x == 0.0 { 0.0 } else { *x };
        assert_eq!(&a_fijo_js(x, *d), e, "({x:e}).toFixed({d})");
    }
}

#[test]
fn math_round_como_javascript() {
    let mut az = Azar::new(0x5EED_0012);
    let casos = dobles_al_azar(&mut az, 6000);
    let esperado = en_node(
        "redondeo",
        casos.iter().map(|x| Valor::Numero(*x)).collect(),
    );
    for (x, e) in casos.iter().zip(&esperado) {
        assert_eq!(&numero_a_texto(redondear_js(*x)), e, "Math.round({x:e})");
    }
}

/// Cadenas con caracteres de 1 y 2 unidades UTF-16 mezclados, para que los límites caigan a
/// menudo en medio de una pareja de sustitutos.
fn cadenas_utf16(az: &mut Azar, n: usize) -> Vec<String> {
    const PIEZAS: [&str; 12] = [
        "a", "b", "ñ", "é", " ", "\n", "😀", "🧠", "𝒜", "\u{FFFF}", "—", "…",
    ];
    (0..n)
        .map(|_| {
            let k = az.hasta(14);
            (0..k).map(|_| *az.elegir(&PIEZAS)).collect::<String>()
        })
        .collect()
}

#[test]
fn longitud_y_cortes_utf16_como_javascript() {
    let mut az = Azar::new(0x5EED_0013);
    let cadenas = cadenas_utf16(&mut az, 4000);
    let esperado = en_node("longitud", textos(&cadenas));
    for (s, e) in cadenas.iter().zip(&esperado) {
        assert_eq!(&longitud_utf16(s).to_string(), e, "length de {s:?}");
    }
    let casos: Vec<(String, usize, usize)> = cadenas
        .into_iter()
        .map(|s| {
            let n = longitud_utf16(&s) + 3;
            let (a, b) = (az.hasta(n), az.hasta(n));
            (s, a, b)
        })
        .collect();
    let args: Vec<Valor> = casos
        .iter()
        .map(|(s, a, b)| {
            Valor::Lista(vec![
                Valor::Texto(s.clone()),
                Valor::Numero(*a as f64),
                Valor::Numero(*b as f64),
            ])
        })
        .collect();
    let llano = en_node("corte_js", args.clone());
    let d6 = en_node("corte_d6", args);
    let mut partidos = 0;
    for (((s, a, b), llano), d6) in casos.iter().zip(&llano).zip(&d6) {
        let propio = cortar_utf16(s, *a, *b);
        // El recorte sin partir parejas de sustitutos se reproduce exacto (Node lo calcula aparte
        // con la misma definición)...
        assert_eq!(propio, d6, "D-6 de {s:?}[{a}..{b}]");
        // ... y cuando `slice` no parte ninguna pareja el resultado es el de JavaScript.
        if llano == "PARTIDO" {
            partidos += 1;
        } else {
            assert_eq!(propio, llano, "slice de {s:?}[{a}..{b}]");
        }
    }
    assert!(
        partidos > 100,
        "la muestra debe partir parejas a menudo ({partidos})"
    );
}
