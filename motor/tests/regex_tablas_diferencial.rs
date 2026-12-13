#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Tablas EXHAUSTIVAS del motor de expresiones regulares contra Node.
//!
//! Recorre todo el plano basico (U+0000 a U+FFFF, sin sustitutos) y compara con Node:
//! la mayuscula canonica de la bandera `i`, la pertenencia a `\s`, `\w`, `\d` y sus
//! negaciones, `.`, los terminadores de linea de `^`/`$` con `m`, `\b`, y la igualdad
//! entre caracteres con `i` para literales y clases (todos los pares de caracteres con
//! caja, que es donde el pliegue de JavaScript tiene sus excepciones).
//!
//! Oráculo CONGELADO: `tests/datos/regex_tablas_diferencial_node.json`, grabado el 2026-12-10 con `congelar_llamadas.mjs`
//! (Node 24) a partir de las entradas de esta misma prueba (el plano básico entero, sin azar). Ya no lanza `node`; tras borrarlo el
//! JSON se mantiene como los vectores del instalador (D-369): se edita a propósito revisando el diff.
//! Plataforma: independiente.

mod comun;
mod regex_comun;

use engram_motor::json::Valor;
use engram_motor::regex::plegado::canonicalizar;
use engram_motor::regex::Regex;
use regex_comun::guion_libre;

/// Puntos de codigo del plano basico sin sustitutos.
fn plano_basico() -> impl Iterator<Item = u32> {
    (0..=0xFFFFu32).filter(|c| !(0xD800..=0xDFFF).contains(c))
}

fn caracter(cp: u32) -> char {
    char::from_u32(cp).unwrap()
}

fn re(p: &str, b: &str) -> Regex {
    Regex::nueva(p, b).unwrap()
}

/// Escapa un punto de codigo como `\uHHHH` para construir el patron.
/// Caso de pertenencia: clave del guion, patron, banderas y como armar el texto de prueba.
type CasoPertenencia = (&'static str, &'static str, &'static str, fn(char) -> String);

fn escape(cp: u32) -> String {
    format!("\\u{cp:04x}")
}

/// Desfase de version de datos Unicode, NO un fallo del motor: `canonicalizar` usa
/// `to_uppercase` de la biblioteca estandar, asi que sus tablas son las de la cadena de
/// herramientas de Rust, y estas son posteriores a las de ICU del Node de comparacion.
/// Se toleran solo estos pares y solo si Node responde "el propio caracter" (no les da
/// mayuscula) mientras el motor si.
/// - Tres letras latinas anadidas en Unicode 17 (visto con rustc 1.99; Node 24 trae ICU 77
///   y Unicode 16). Un Node con ICU 78 o posterior coincide y la excepcion deja de usarse.
/// - Cuatro pares mas que aparecen con rustc 1.100 (Linux); Node 22.12 y Node 24 los
///   tratan igual, sin mayuscula, por lo que el origen es la std de Rust y no el Node.
const DESFASE_UNICODE: [(u32, u32); 7] = [
    (0xA7CF, 0xA7CE),
    (0xA7D3, 0xA7D2),
    (0xA7D5, 0xA7D4),
    (0x0277, 0xA7DD),
    (0x027C, 0xA7E2),
    (0xAB4B, 0xAB6C),
    (0xAB4C, 0xAB6D),
];

const GUION_TABLAS: &str = r#"
const canon = [];
const bits = { s: '', S: '', w: '', wi: '', W: '', Wi: '', d: '', D: '', dot: '', ini: '', fin: '', b: '', B: '' };
const res = { s: /\s/, S: /\S/, w: /\w/, wi: /\w/i, W: /\W/, Wi: /\W/i, d: /\d/, D: /\D/, dot: /./, ini: /^b/m, fin: /a$/m, b: /\b/, B: /\B/ };
for (let cp = 0; cp <= 0xffff; cp++) {
  if (cp >= 0xd800 && cp <= 0xdfff) continue;
  const ch = String.fromCharCode(cp);
  const u = ch.toUpperCase();
  let c;
  if (u.length !== 1) c = cp;
  else { const cu = u.charCodeAt(0); c = (cp >= 128 && cu < 128) ? cp : cu; }
  canon.push(c);
  for (const k of Object.keys(res)) {
    const t = k === 'ini' ? ch + 'b' : k === 'fin' ? 'a' + ch : ch;
    bits[k] += res[k].test(t) ? '1' : '0';
  }
}
process.stdout.write(JSON.stringify({ canon, bits }));
"#;

#[test]
fn canonico_y_pertenencias_de_todo_el_plano_basico() {
    let v = guion_libre("regex_tablas_diferencial_node.json", GUION_TABLAS);
    let canon = v.campo("canon").unwrap().como_lista().unwrap();
    let bits = v.campo("bits").unwrap();
    let cps: Vec<u32> = plano_basico().collect();
    assert_eq!(canon.len(), cps.len());

    // 1. Mayuscula canonica: la funcion del motor contra la definicion de la especificacion.
    let mut distintas = Vec::new();
    for (cp, esperado) in cps.iter().zip(canon) {
        let obtenido = canonicalizar(caracter(*cp)) as u32;
        let tolerado =
            *esperado == Valor::Numero(*cp as f64) && DESFASE_UNICODE.contains(&(*cp, obtenido));
        if Valor::Numero(obtenido as f64) != *esperado && !tolerado {
            distintas.push(format!(
                "U+{cp:04X}: motor U+{obtenido:04X}, node {esperado:?}"
            ));
        }
    }
    assert!(
        distintas.is_empty(),
        "{} canonicos distintos, p. ej.:\n{}",
        distintas.len(),
        distintas
            .iter()
            .take(15)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );

    // 2. Pertenencias, uno a uno, a traves del propio motor de regex.
    let casos: [CasoPertenencia; 13] = [
        ("s", r"\s", "", |c| c.to_string()),
        ("S", r"\S", "", |c| c.to_string()),
        ("w", r"\w", "", |c| c.to_string()),
        ("wi", r"\w", "i", |c| c.to_string()),
        ("W", r"\W", "", |c| c.to_string()),
        ("Wi", r"\W", "i", |c| c.to_string()),
        ("d", r"\d", "", |c| c.to_string()),
        ("D", r"\D", "", |c| c.to_string()),
        ("dot", ".", "", |c| c.to_string()),
        ("ini", "^b", "m", |c| format!("{c}b")),
        ("fin", "a$", "m", |c| format!("a{c}")),
        ("b", r"\b", "", |c| c.to_string()),
        ("B", r"\B", "", |c| c.to_string()),
    ];
    for (clave, patron, banderas, texto) in casos {
        let esperado = bits.campo(clave).unwrap().como_texto().unwrap();
        let r = re(patron, banderas);
        let mut obtenido = String::with_capacity(cps.len());
        for cp in &cps {
            let t = texto(caracter(*cp));
            obtenido.push(if r.coincide(&t).unwrap() { '1' } else { '0' });
        }
        let malos: Vec<String> = esperado
            .chars()
            .zip(obtenido.chars())
            .zip(&cps)
            .filter(|((a, b), _)| a != b)
            .map(|(_, cp)| format!("U+{cp:04X}"))
            .collect();
        assert!(
            malos.is_empty(),
            "{patron} /{banderas}: {} diferencias con Node, p. ej. {:?}",
            malos.len(),
            &malos[..malos.len().min(10)]
        );
    }
}

const GUION_PARES: &str = r#"
const esc = (cp) => '\\u' + cp.toString(16).padStart(4, '0');
const cased = [];
for (let cp = 0; cp <= 0xffff; cp++) {
  if (cp >= 0xd800 && cp <= 0xdfff) continue;
  const ch = String.fromCharCode(cp);
  if (ch.toUpperCase() !== ch || ch.toLowerCase() !== ch) cased.push(cp);
}
// Muestra reproducible de caracteres sin caja (deben casar solo consigo mismos).
const planos = [];
for (let cp = 0; cp <= 0xffff && planos.length < 400; cp += 163) {
  if (cp >= 0xd800 && cp <= 0xdfff) continue;
  if (!cased.includes(cp)) planos.push(cp);
}
const universo = cased.concat(planos);
const salida = { literal: {}, clase: {}, negada: {} };
for (const a of universo) {
  const rl = new RegExp('^' + esc(a) + '$', 'i');
  const rc = new RegExp('^[' + esc(a) + ']$', 'i');
  const rn = new RegExp('^[^' + esc(a) + ']$', 'i');
  const l = [], c = [], n = [];
  for (const b of universo) {
    const t = String.fromCharCode(b);
    if (rl.test(t)) l.push(b);
    if (rc.test(t)) c.push(b);
    if (!rn.test(t)) n.push(b); // la negada se guarda al reves: lo que NO casa es corto
  }
  salida.literal[a] = l; salida.clase[a] = c; salida.negada[a] = n;
}
process.stdout.write(JSON.stringify({ universo, salida }));
"#;

#[test]
fn igualdad_con_i_entre_todos_los_pares_con_caja() {
    let v = guion_libre("regex_tablas_diferencial_node.json", GUION_PARES);
    let universo: Vec<u32> = v
        .campo("universo")
        .unwrap()
        .como_lista()
        .unwrap()
        .iter()
        .map(|x| x.como_numero().unwrap() as u32)
        .collect();
    let salida = v.campo("salida").unwrap();
    let mut diferencias = Vec::new();
    let mut pares = 0usize;
    for (forma, prefijo, sufijo) in [
        ("literal", "", ""),
        ("clase", "[", "]"),
        ("negada", "[^", "]"),
    ] {
        let tabla = salida.campo(forma).unwrap().como_objeto().unwrap();
        for (clave, esperados) in tabla.iter() {
            let a: u32 = clave.parse().unwrap();
            let patron = format!("^{prefijo}{}{sufijo}$", escape(a));
            let r = re(&patron, "i");
            let esperados: Vec<u32> = esperados
                .como_lista()
                .unwrap()
                .iter()
                .map(|x| x.como_numero().unwrap() as u32)
                .collect();
            let obtenidos: Vec<u32> = universo
                .iter()
                .copied()
                .filter(|b| r.coincide(&caracter(*b).to_string()).unwrap() != (forma == "negada"))
                .collect();
            pares += universo.len();
            if obtenidos != esperados {
                diferencias.push(format!(
                    "{patron} (U+{a:04X}): node {esperados:04X?} vs motor {obtenidos:04X?}"
                ));
            }
        }
    }
    println!("pares con caja comparados: {pares}");
    assert!(
        diferencias.is_empty(),
        "{} diferencias, p. ej.:\n{}",
        diferencias.len(),
        diferencias
            .iter()
            .take(8)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
