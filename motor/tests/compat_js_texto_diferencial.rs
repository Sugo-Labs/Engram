//! Prueba DIFERENCIAL de `compat_js::{sin_marcas_nfd, comparar_locale, analizar_flotante_js,
//! analizar_entero_js}` contra los incorporados de Node (`normalize('NFD')`, `localeCompare`,
//! `parseFloat` y `parseInt`).
//!
//! NFD se contrasta con TODOS los puntos de código (los que cambian se comparan con su
//! resultado, los demás deben salir idénticos) y con miles de secuencias al azar hechas de
//! letras, descomponibles, Hangul y marcas de cualquier clase (para el orden canónico).
//! `localeCompare` se contrasta con miles de pares ASCII al azar (puntuación, dígitos,
//! caja, ignorables); lo que no es ASCII es divergencia aceptada y no se contrasta.
//!
//! Oráculo CONGELADO: `tests/datos/compat_js_texto_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija).
//! El recorrido de todos los puntos de código se guarda como una huella por bloque de 0x1000 (la
//! respuesta entera pesa 10 MB). Ya no lanza `node`; tras borrarlo el JSON se mantiene como los
//! vectores del instalador (D-369): se edita a propósito revisando el diff. Plataforma:
//! independiente.

mod comun;

const ORACULO: &str = "compat_js_texto_diferencial_node.json";

use comun::congelado::{evaluar_huellas, evaluar_js, huella_de_valor};
use comun::Azar;
use engram_motor::compat_js::{
    analizar_entero_js, analizar_flotante_js, comparar_locale, sin_marcas_nfd,
};
use engram_motor::json::numero_a_texto;
use engram_motor::json::Valor;
use std::cmp::Ordering;

fn texto(s: &str) -> Valor {
    Valor::Texto(s.to_string())
}

#[test]
fn nfd_sin_marcas_con_todos_los_puntos_de_codigo() {
    // Node recorre bloques de 0x1000 puntos de código y devuelve la salida de cada uno.
    let casos: Vec<Valor> = (0..0x110000u32 / 0x1000)
        .map(|b| Valor::Numero(b as f64))
        .collect();
    // Huellas: la respuesta entera (1,1 millones de textos) pesa 5,5 MB; cada bloque se reduce a una.
    let r = evaluar_huellas(
        ORACULO,
        None,
        "const out = []; for (let c = caso * 0x1000; c < (caso + 1) * 0x1000; c++) { if (c >= 0xd800 && c <= 0xdfff) continue; const s = String.fromCodePoint(c); out.push(s.normalize('NFD').replace(/[\\u0300-\\u036f]/g, '')); } return out;",
        &Valor::Lista(casos),
        &[],
        None,
    );
    assert_eq!(r.len(), 0x110000 / 0x1000);
    let mut visto = 0usize;
    let mut cambiados = 0usize;
    for (b, esperado_bloque) in r.iter().enumerate() {
        let mut propio = Vec::new();
        for c in (b as u32 * 0x1000)..((b as u32 + 1) * 0x1000) {
            let Some(ch) = char::from_u32(c) else {
                continue;
            };
            let sin = sin_marcas_nfd(&ch.to_string());
            visto += 1;
            if sin != ch.to_string() {
                cambiados += 1;
            }
            propio.push(texto(&sin));
        }
        assert_eq!(
            &huella_de_valor(&Valor::Lista(propio)),
            esperado_bloque,
            "bloque U+{:04X}..U+{:04X}",
            b * 0x1000,
            (b + 1) * 0x1000 - 1
        );
    }
    assert!(visto > 1_100_000, "se recorrieron {visto} puntos de código");
    assert!(cambiados > 2000, "cambian {cambiados} puntos de código");
}

#[test]
fn nfd_sin_marcas_con_secuencias_al_azar() {
    let mut az = Azar::new(0x5EED_0301);
    // Piezas: letras, tildes sueltas, descomponibles, Hangul, marcas fuera del bloque
    // 0300..036F de clases distintas (hebreas, árabes, devanagari, tibetanas) y espacios.
    let piezas: Vec<char> = "aeiouAEIOUnNcC ñÑüÜáéíóúÁÉÍÓÚçÇ\u{300}\u{301}\u{303}\u{308}\u{323}\u{327}\u{328}\u{345}\u{344}\u{2126}\u{212B}\u{1E9B}\u{F73}\u{F71}\u{F72}\u{5B0}\u{5B4}\u{5B7}\u{5BC}\u{5C1}\u{5C2}\u{5D0}\u{64B}\u{64C}\u{651}\u{652}\u{627}\u{93C}\u{94D}\u{915}\u{3099}\u{309A}\u{3042}한글\u{D7A3}\u{AC00}\u{1100}\u{1161}\u{11A8}\u{1F80}\u{1FBA}\u{1D15E}\u{1D165}\u{1D16D}\u{10A0F}\u{10A38}z9-_".chars().collect();
    let casos: Vec<String> = (0..6000)
        .map(|_| {
            let n = 1 + az.hasta(8);
            (0..n).map(|_| *az.elegir(&piezas)).collect::<String>()
        })
        .collect();
    let esperado = evaluar_js(
        ORACULO,
        "return caso.normalize('NFD').replace(/[\\u0300-\\u036f]/g, '');",
        &Valor::Lista(casos.iter().map(|c| texto(c)).collect()),
    );
    for (c, e) in casos.iter().zip(esperado.como_lista().unwrap()) {
        assert_eq!(sin_marcas_nfd(c), e.como_texto().unwrap(), "NFD de {c:?}");
    }
}

#[test]
fn locale_compare_ascii_como_node() {
    let mut az = Azar::new(0x5EED_0302);
    let piezas: Vec<char> = "abcxyzABCXYZ019-_ .,;:!?'\"()[]{}@*/\\&#%`^+<=>|~$\t\n\r\u{1}\u{7f}"
        .chars()
        .collect();
    let mut pares: Vec<(String, String)> = Vec::new();
    for _ in 0..8000 {
        let n = az.hasta(5);
        let a: String = (0..n).map(|_| *az.elegir(&piezas)).collect();
        // La mitad de los pares comparten raíz para llegar a los desempates de caja y prefijo.
        let b = if az.chance(50) {
            let t = az.hasta(3);
            let mut s = a.clone();
            if t == 0 {
                s = s.to_uppercase();
            } else if t == 1 {
                s.push(*az.elegir(&piezas));
            } else {
                s.insert(0, *az.elegir(&piezas));
            }
            s
        } else {
            let m = az.hasta(5);
            (0..m).map(|_| *az.elegir(&piezas)).collect()
        };
        pares.push((a, b));
    }
    pares.extend([
        ("a-b".to_string(), "ab".to_string()),
        ("a".to_string(), "A".to_string()),
        (String::new(), String::new()),
        ("topic-a".to_string(), "topic_a".to_string()),
    ]);
    let casos = Valor::Lista(
        pares
            .iter()
            .map(|(a, b)| Valor::Lista(vec![texto(a), texto(b)]))
            .collect(),
    );
    let esperado = evaluar_js(
        ORACULO,
        "return Math.sign(caso[0].localeCompare(caso[1]));",
        &casos,
    );
    for ((a, b), e) in pares.iter().zip(esperado.como_lista().unwrap()) {
        let r = match comparar_locale(a, b) {
            Ordering::Less => -1.0,
            Ordering::Equal => 0.0,
            Ordering::Greater => 1.0,
        };
        assert_eq!(r, e.como_numero().unwrap(), "localeCompare({a:?}, {b:?})");
    }
}

/// Texto de un doble como lo imprimiría el guion de Node (`-0` explícito).
fn doble_a_texto(x: f64) -> String {
    if x == 0.0 && x.is_sign_negative() {
        "-0".to_string()
    } else {
        numero_a_texto(x)
    }
}

/// Cadenas con prefijos numéricos, signos, exponentes, espacios y basura.
fn cadenas_numericas(az: &mut Azar, n: usize) -> Vec<String> {
    const P: &[&str] = &[
        "",
        " ",
        "\t",
        "\n",
        "\u{A0}",
        "\u{FEFF}",
        "\u{85}",
        "0",
        "1",
        "7",
        "9",
        "00",
        "12",
        "-",
        "+",
        ".",
        "e",
        "E",
        "e+",
        "e-",
        "x",
        "0x",
        "a",
        "F",
        "_",
        "Infinity",
        "inf",
        "NaN",
        "1e3",
        "5.",
        ".5",
        "٣",
        "1,5",
        "123456789012345678901234567890",
        "99999999999999999999999999",
        "e999999999999999999999",
        "0.0000001",
        "1e-400",
        "1e400",
        "4.9e-324",
    ];
    (0..n)
        .map(|_| {
            let k = 1 + az.hasta(5);
            (0..k).map(|_| *az.elegir(P)).collect::<String>()
        })
        .collect()
}

#[test]
fn parse_float_y_parse_int_como_node() {
    let mut az = Azar::new(0x5EED_0303);
    let mut casos = cadenas_numericas(&mut az, 8000);
    casos.extend(
        [
            "0.9",
            "0.9x",
            "  0.85  ",
            "-0",
            "-0.0",
            "+.5",
            ".e3",
            "5.e3",
            "5.e",
            "1e",
            "1e+",
            "1e+5x",
            "Infinityx",
            "-Infinity",
            "+Infinity",
            "infinity",
            "0x10",
            "1_000",
            "٣",
            "",
            " ",
            "-",
            ".",
            "9007199254740993",
            "0.1e1",
            "00012",
            "-00012.5e-1",
            "1.7976931348623159e308",
        ]
        .map(String::from),
    );
    let entrada = Valor::Lista(casos.iter().map(|c| texto(c)).collect());
    let flotantes = evaluar_js(
        ORACULO,
        "const n = parseFloat(caso); return Object.is(n, -0) ? '-0' : String(n);",
        &entrada,
    );
    let enteros = evaluar_js(
        ORACULO,
        "const n = parseInt(caso, 10); return Object.is(n, -0) ? '-0' : String(n);",
        &entrada,
    );
    let mut validos = 0;
    for ((c, f), e) in casos
        .iter()
        .zip(flotantes.como_lista().unwrap())
        .zip(enteros.como_lista().unwrap())
    {
        assert_eq!(
            doble_a_texto(analizar_flotante_js(c)),
            f.como_texto().unwrap(),
            "parseFloat({c:?})"
        );
        assert_eq!(
            doble_a_texto(analizar_entero_js(c)),
            e.como_texto().unwrap(),
            "parseInt({c:?}, 10)"
        );
        validos += usize::from(!analizar_flotante_js(c).is_nan());
    }
    assert!(validos > 3000, "la muestra debe tener números ({validos})");
}
