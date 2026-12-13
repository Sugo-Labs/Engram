#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

//! Prueba DIFERENCIAL de `config` contra `src/env.js` de Node (importado en solo
//! lectura; los `.env` son ficheros temporales, nunca el real).
//!
//! Se compara el entorno RESULTANTE tras `loadEnv(fichero)` (analizador nativo de
//! Node, precedencia sobre el entorno del proceso y lectura dual MIURA_* -> ENGRAM_*)
//! con el de `Config::cargar_env`, sobre una batería de casos raros escritos a mano y
//! 2.000 ficheros al azar (semilla fija). Además se contrastan `booleano` con
//! `interpretarBool` de `src/env-catalog.js` y `entero` con `parseInt(x, 10)`.
//!
//! Oráculo CONGELADO: `tests/datos/config_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija). Ya no
//! lanza `node`; tras borrarlo el JSON se mantiene como los vectores del instalador (D-369): se edita a
//! propósito revisando el diff. Plataforma: independiente.
//!
//! Calibración: el analizador nativo de `.env` cambió entre versiones de Node (22.12 conserva tabuladores
//! y comentarios en línea cuando falta el salto de línea final; 24, con el que se calibró el motor, los
//! recorta). La puerta que antes omitía la prueba con un Node anterior vive ahora en el generador, que
//! se niega a grabar con un Node menor que 24: el oráculo congelado es siempre el del analizador calibrado.

mod comun;

use comun::congelado::{salida, Arg};
use comun::{dir_temporal, Azar};
use engram_motor::cifra::hex_codificar;
use engram_motor::config::Config;

/// Entorno del proceso simulado: comprueba precedencia y dual-read desde el entorno.
const BASE: [(&str, &str); 3] = [
    ("PRE_EXISTENTE", "del_proceso"),
    ("ENGRAM_YA", "ya"),
    ("MIURA_VIEJA_PROC", "7"),
];

const GUION_ENV: &str = r#"
const fs = require('fs'); const { pathToFileURL } = require('url'); const path = require('path');
(async () => {
  const { loadEnv } = await import(pathToFileURL(path.join(process.argv[2], 'src', 'env.js')).href);
  const base = JSON.parse(process.argv[3]);
  const hex = s => Buffer.from(s, 'utf8').toString('hex');
  const salida = [];
  for (const f of fs.readFileSync(process.argv[1], 'utf8').split('\n')) {
    for (const k of Object.keys(process.env)) delete process.env[k];
    for (const [k, v] of base) process.env[k] = v;
    loadEnv(f);
    const pares = Object.keys(process.env).sort().map(k => hex(k) + ':' + (process.env[k] === undefined ? 'UNDEF' : hex(process.env[k])));
    salida.push(pares.join(' '));
  }
  process.stdout.write(salida.join('\n'));
})();
"#;

fn volcar(c: &Config) -> String {
    let mut pares: Vec<(&str, &str)> = c.variables().collect();
    pares.sort();
    pares
        .iter()
        .map(|(k, v)| {
            format!(
                "{}:{}",
                hex_codificar(k.as_bytes()),
                hex_codificar(v.as_bytes())
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn comparar(muestras: &[String], etiqueta: &str) {
    let dir = dir_temporal("config");
    let mut rutas = Vec::new();
    for (i, m) in muestras.iter().enumerate() {
        let p = dir.join(format!("m{i}.env"));
        std::fs::write(&p, m).unwrap();
        rutas.push(p.to_string_lossy().into_owned());
    }
    let base_json = format!(
        "[{}]",
        BASE.iter()
            .map(|(k, v)| format!("[\"{k}\",\"{v}\"]"))
            .collect::<Vec<_>>()
            .join(",")
    );
    let de_node = salida(
        "config_diferencial_node.json",
        GUION_ENV,
        &[Arg::Ficheros(muestras), Arg::Raiz, Arg::Texto(&base_json)],
    );
    let esperados: Vec<&str> = de_node.split('\n').collect();
    assert_eq!(
        esperados.len(),
        muestras.len(),
        "{etiqueta}: Node devolvió otro número de resultados"
    );
    let mut diferencias = 0;
    for (i, (m, esperado)) in muestras.iter().zip(esperados).enumerate() {
        let mut c = Config::desde_pares(BASE);
        c.cargar_env(std::path::Path::new(&rutas[i])).unwrap();
        let propio = volcar(&c);
        if propio != esperado {
            diferencias += 1;
            if diferencias <= 5 {
                eprintln!("{etiqueta}: DIFERENCIA en la muestra {m:?}\n  node: {esperado}\n  rust: {propio}");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(
        diferencias,
        0,
        "{etiqueta}: {diferencias} muestras de {} difieren de Node",
        muestras.len()
    );
}

#[test]
fn bateria_de_casos_raros() {
    let casos: Vec<String> = [
        "A=1",
        "A=1\n",
        "A=1\r\nB=2\r\n",
        "A = 1 ",
        "  A=1",
        "\tA=1",
        "A=\tx\t",
        "A=",
        "A=\nB=2",
        "A= \nB=2",
        "A",
        "A\nB=1",
        "=x",
        " =x",
        "A==b",
        "A=b=c",
        "export A=1",
        "export  A=1",
        "export\tA=1",
        "EXPORT A=1",
        "export A",
        "exportA=1",
        "export =1",
        "A=\"x y\"",
        "A='x y'",
        "A=`x y`",
        "A=\"x\" # c",
        "A=\"x\"y",
        "A=\"x\\ny\"",
        "A='x\\ny'",
        "A=`x\\ny`",
        "A=\"a\nb\"",
        "A='a\nb'",
        "A=\"a\r\nb\"",
        "A=\"sin cerrar",
        "A=\"sin cerrar\nB=2",
        "A='sin cerrar",
        "A=\"",
        "A='",
        "A=\"\"",
        "A=''",
        "A=\"\" x",
        "A=\"a'b\"",
        "A='a\"b'",
        "A= \"x\"",
        "A=  'x'  ",
        "A=v # c",
        "A=v#c",
        "A=v #c\nB=2",
        "A=#c",
        "A= #c",
        "# solo comentario",
        "#A=1\nB=2",
        "  # c\nA=1",
        "A=\"#no\"",
        "A='#no'",
        "A=\"x#y\" #z",
        "A=1\nA=2",
        "A=1\nB=2\nA=3",
        "PRE_EXISTENTE=fichero",
        "ENGRAM_YA=fichero",
        "MIURA_VIEJA_PROC=fichero",
        "MIURA_B=1",
        "MIURA_RECALL_C=2",
        "MIURA_RECALL_D=3\nENGRAM_D=4",
        "ENGRAM_E=5\nMIURA_E=6",
        "MIURA_=x",
        "MIURA_RECALL_=y",
        "\n\n\nA=1\n\n\n",
        "A=1\n\n\n   \n\nB=2",
        "   \n  A=1",
        "A=\u{e9}\u{4e2d}\u{1F600}",
        "\u{e9}=1",
        "A=\"\u{e9}\\n\u{4e2d}\"",
        "A=ruta\\con\\barras",
        "A=\"C:\\x\\ny\"",
        "A=1\rB=2",
        "A=\"x\"\r\nB='y'\r\n",
        "A=\"a\\\\nb\"",
        "A=\"a\\nb\\n\"",
        "A=\\n",
        "K=v1\nexport K=v2",
        "A=\"x\"\"y\"",
        "A='x''y'",
        "A=`x`y`",
        "A = \"  espacios  \"",
        "A= x y z ",
        "A=\"multi\nlinea\nvalor\"\nB=2",
        "A=\"abierta\nB=\"cerrada\"\nC=3",
        "A=1 # c1 # c2",
        "# a
  # b=1",
        "
  # b=1",
        "export A=
B=1",
        "= #x=1",
        "A=1
  # b=1
C=2",
        "export  A=1",
        "A= 
  
B=2",
        "A=\"1\" # c1 # c2",
        "A='1' #",
        "#\nA=1",
        "A=1#\nB=2",
        "a=minuscula",
        "A B=1",
        "A.B=1",
        "A-B=1",
        "1A=1",
        "A\t=1",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    comparar(&casos, "bateria");
}

/// Trozos con los que se arman ficheros hostiles. Mayúsculas ASCII para que las
/// claves no choquen por la insensibilidad a mayúsculas de `process.env` en Windows.
const TROZOS: &[&str] = &[
    "A",
    "B",
    "KEY",
    "VAL",
    "V A L",
    "X_Y",
    "\u{b}",
    "\u{c}",
    "\u{a0}",
    "V1",
    "export ",
    "export  ",
    "=",
    "=",
    "==",
    " ",
    "  ",
    "\t",
    "\n",
    "\n",
    "\n",
    "\r\n",
    "\r",
    "#",
    "# NOTA",
    "\"",
    "\"",
    "'",
    "'",
    "`",
    "\\n",
    "\\",
    "\u{e9}",
    "\u{4e2d}",
    "\u{1F600}",
    "$X",
    ";",
    "MIURA_B",
    "MIURA_RECALL_C",
    "ENGRAM_Z",
    "PRE_EXISTENTE",
    ",",
    ":",
];

#[test]
fn dos_mil_ficheros_al_azar_iguales_a_node() {
    let mut r = Azar::new(0x5EED_0005);
    let muestras: Vec<String> = (0..2_000)
        .map(|_| {
            let n = 1 + r.hasta(30);
            (0..n).map(|_| *r.elegir(TROZOS)).collect::<String>()
        })
        .collect();
    comparar(&muestras, "azar");
}

#[test]
fn booleanos_y_enteros_como_en_node() {
    let valores = [
        "", "0", "1", "2", "true", "TRUE", "True", " true ", "false", "FALSE", " False", "off",
        "on", "yes", "no", "si", "-1", "1.0", "\t1", "0 ", "tru", "falsee", "00", "2x",
    ];
    let enteros = [
        "42",
        "  -7xyz",
        "0x10",
        "abc",
        "",
        "+5",
        "3.9",
        "-0",
        "007",
        "  12  ",
        "1e3",
        "\t9",
        "9007199254740991",
        "-9007199254740991",
        "٣",
        "- 5",
        "--5",
        "12 34",
        ".5",
        "1_000",
    ];
    let guion = r#"
const { pathToFileURL } = require('url'); const path = require('path');
(async () => {
  const { interpretarBool } = await import(pathToFileURL(path.join(process.argv[1], 'src', 'env-catalog.js')).href);
  const hex = s => Buffer.from(s, 'utf8').toString('hex');
  const bools = JSON.parse(process.argv[2]); const ints = JSON.parse(process.argv[3]);
  const sal = [];
  for (const v of bools) for (const d of [true, false]) sal.push(String(interpretarBool(v === '\u0000' ? null : v, d)));
  for (const v of ints) { const n = parseInt(v, 10); sal.push(Number.isNaN(n) ? 'NaN' : String(n)); }
  process.stdout.write(sal.join('\n'));
})();
"#;
    // Las cadenas viajan como JSON generado con el propio motor: de paso lo ejercita.
    use engram_motor::json::{escribir, Valor};
    let lista = |xs: &[&str]| {
        escribir(&Valor::Lista(
            xs.iter().map(|s| Valor::Texto((*s).to_string())).collect(),
        ))
        .unwrap()
    };
    let de_node = salida(
        "config_diferencial_node.json",
        guion,
        &[
            Arg::Raiz,
            Arg::Texto(&lista(&valores)),
            Arg::Texto(&lista(&enteros)),
        ],
    );
    let esperados: Vec<&str> = de_node.split('\n').collect();
    let mut i = 0;
    for v in valores {
        let c = Config::desde_pares([("X", v)]);
        for d in [true, false] {
            assert_eq!(
                c.booleano("X", d).to_string(),
                esperados[i],
                "booleano {v:?} con defecto {d}"
            );
            i += 1;
        }
    }
    // D-731: los enteros ya no se leen con `parseInt` (se retiró `Config::entero`, sin lectores);
    // los números del `.env` van por `Config::numero` con la regla del catálogo, que prueba
    // `config::pruebas`. Lo que Node respondió para ellos sigue en el oráculo y se salta entero.
    assert_eq!(i + enteros.len(), esperados.len());
}
