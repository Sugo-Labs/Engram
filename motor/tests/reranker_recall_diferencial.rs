#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

//! Prueba DIFERENCIAL del lado del recall del reranker contra `src/reranker.js` de Node
//! (funciones puras: sin cargar el modelo, con puntuaciones sinteticas).
//!
//! Se compara, caso a caso, lo que da el codigo REAL de Node con lo que da Rust:
//! - la puerta del recall (`resolveRerankGate`): exhaustiva (3 x 2 x 2);
//! - las variables de entorno (`rerankPool`, `rerankTrunc`, `rerankMode`,
//!   `rerankerEnabled`) con valores fijos por rama y miles al azar;
//! - el texto de cada documento (`docText`: `trim`, recorte en unidades UTF-16);
//! - la reordenacion (`applyRerank`): modos `replace` y `rrf`, tramo, cola, empates,
//!   desajuste de longitudes, a nivel de bit en las puntuaciones anotadas.
//!
//! Divergencias CONOCIDAS y acotadas (cada una con su caso fijo propio, no al azar):
//! - D-6: si el recorte de la lesson cae entre las dos mitades de un emoji, Node deja un
//!   sustituto suelto y Rust retrocede una unidad. El oraculo calcula el texto esperado.
//! - Puntuaciones no finitas (`NaN`, infinitos) y constante RRF 0: Node sigue con un orden
//!   que depende del `sort`; Rust lo rechaza con error tipado y el recall degrada.
//!
//! Oráculo CONGELADO: `tests/datos/reranker_recall_diferencial_node.json`, grabado el 2026-12-10 con
//! `congelar_llamadas.mjs` (Node 24) a partir de las entradas de esta misma prueba (semilla fija), una
//! llamada por grupo de casos, con `oraculo_reranker_recall.cjs` como guion. Ya no lanza `node`; el JSON
//! se mantiene como los vectores del instalador (D-369): se edita a propósito revisando el diff.
//! Plataforma: independiente.

mod comun;

use comun::congelado::{salida, Arg};
use comun::Azar;
use engram_motor::catalogo::entorno_de_node::{traducir, Traduccion};
use engram_motor::cifra::hex_codificar;
use engram_motor::error::ErrorReranker;
use engram_motor::reranker::ajustes::{VAR_POOL, VAR_TRUNC};
use engram_motor::reranker::{
    activo_por_entorno, aplicar_rerank, resolver_compuerta, texto_documento, Ajustes, Modo,
};

/// Clave del guion en el oráculo congelado. Era el texto entero de `oraculo_reranker_recall.cjs`,
/// incrustado con `include_str!`; el `.cjs` salió con Node (D-724) y el JSON guarda ahora este nombre
/// en su lugar (el texto sigue en el historial de git). Como el texto llegaba con los finales de línea
/// del `autocrlf` de cada máquina, la clave tampoco depende ya de ellos.
const ORACULO: &str = "oraculo_reranker_recall.cjs (retirado con Node: ver el historial de git)";

/// Un caso: la linea para Node y lo que Rust da para el.
struct Caso {
    linea: String,
    propio: String,
}

fn hex(texto: &str) -> String {
    format!("x{}", hex_codificar(texto.as_bytes()))
}

fn hex_opc(texto: Option<&str>) -> String {
    texto.map_or_else(|| "U".to_string(), hex)
}

/// Compara `casos` con lo que el oraculo de Node respondio (congelado); devuelve el numero de casos.
fn comparar(etiqueta: &str, casos: &[Caso]) -> usize {
    let lineas: Vec<&str> = casos.iter().map(|c| c.linea.as_str()).collect();
    let de_node = salida(
        "reranker_recall_diferencial_node.json",
        ORACULO,
        &[Arg::Fichero(&lineas.join("\n")), Arg::Raiz],
    );
    let esperados: Vec<&str> = de_node.split('\n').collect();
    assert_eq!(
        esperados.len(),
        casos.len(),
        "{etiqueta}: otro numero de resultados"
    );
    let mut diferencias = 0;
    for (caso, esperado) in casos.iter().zip(esperados) {
        if caso.propio == SIN_EQUIVALENTE {
            continue;
        }
        if caso.propio != esperado {
            diferencias += 1;
            if diferencias <= 5 {
                eprintln!(
                    "{etiqueta}: DIFERENCIA\n  caso: {}\n  node: {esperado}\n  rust: {}",
                    caso.linea, caso.propio
                );
            }
        }
    }
    assert_eq!(
        diferencias, 0,
        "{etiqueta}: {diferencias} diferencias con Node"
    );
    casos.len()
}

// ── Puerta ─────────────────────────────────────────────────────────────────────────────

#[test]
fn puerta_exhaustiva() {
    let mut casos = Vec::new();
    for (letra, param) in [('u', None), ('t', Some(true)), ('f', Some(false))] {
        for entorno in [false, true] {
            for experimento in [false, true] {
                casos.push(Caso {
                    linea: format!("G {letra} {} {}", u8::from(entorno), u8::from(experimento)),
                    propio: resolver_compuerta(param, entorno, experimento).to_string(),
                });
            }
        }
    }
    assert_eq!(comparar("puerta", &casos), 12);
}

// ── Entorno ────────────────────────────────────────────────────────────────────────────

/// La línea del caso de entorno en el formato del oráculo.
fn linea_entorno(
    pool: Option<&str>,
    trunc: Option<&str>,
    modo: Option<&str>,
    activo: Option<&str>,
) -> String {
    format!(
        "E {} {} {} {}",
        hex_opc(pool),
        hex_opc(trunc),
        hex_opc(modo),
        hex_opc(activo)
    )
}

/// Resultado de un caso cuyo entorno de Node no tiene equivalente en Rust (D-731): no se compara.
const SIN_EQUIVALENTE: &str = "<sin equivalente en Rust>";

fn caso_entorno(
    pool: Option<&str>,
    trunc: Option<&str>,
    modo: Option<&str>,
    activo: Option<&str>,
) -> Caso {
    // D-731: el valor de Node llega con el texto de mismo efecto en Rust; sin equivalente (un tramo
    // o un recorte fuera del rango del catálogo que Node obedecía) el caso no se compara.
    let como_rust = |clave: &str, v: Option<&str>| match v.map(|v| traducir(clave, v)) {
        None => Some(None),
        Some(Traduccion::Texto(t)) => Some(Some(t)),
        Some(Traduccion::NoComparable) => None,
    };
    let (Some(pool_rust), Some(trunc_rust)) =
        (como_rust(VAR_POOL, pool), como_rust(VAR_TRUNC, trunc))
    else {
        return Caso {
            linea: linea_entorno(pool, trunc, modo, activo),
            propio: SIN_EQUIVALENTE.to_string(),
        };
    };
    let a = Ajustes::desde_valores(pool_rust.as_deref(), trunc_rust.as_deref(), modo);
    let modo_txt = match a.modo {
        Modo::Replace => "replace",
        Modo::Rrf => "rrf",
    };
    Caso {
        linea: linea_entorno(pool, trunc, modo, activo),
        propio: format!(
            "{} {} {modo_txt} {}",
            a.pool,
            a.trunc,
            activo_por_entorno(activo)
        ),
    }
}

/// Texto de numero de entorno al azar: digitos, signos, espacios y basura.
fn numero_azar(az: &mut Azar) -> String {
    const PIEZAS: [&str; 24] = [
        "0", "1", "2", "5", "7", "9", "30", "900", "12", "-", "+", " ", "\t", "\n", "\u{A0}",
        "\u{FEFF}", "e", "x", ".", "a", "٣", "_", "1e3", "0x",
    ];
    let n = az.hasta(6);
    (0..n).map(|_| *az.elegir(&PIEZAS)).collect()
}

#[test]
fn entorno_fijos_y_azar() {
    let numeros = [
        "",
        "0",
        "1",
        "30",
        "900",
        " 12",
        "12 ",
        "+7",
        "-7",
        "7abc",
        "abc",
        "1e3",
        "0x10",
        "007",
        "3.9",
        "-0",
        "99999999999999999999",
        "1000000000000000000000",
        "\u{FEFF}5",
        "\u{85}5",
        "٣",
        "1_000",
    ];
    let mut casos = Vec::new();
    for n in numeros {
        casos.push(caso_entorno(Some(n), Some(n), None, None));
    }
    let huge = "9".repeat(400);
    casos.push(caso_entorno(Some(&huge), Some(&huge), None, None));
    for m in ["replace", "rrf", "RRF", " rrf", "Replace", "", "otro"] {
        casos.push(caso_entorno(None, None, Some(m), None));
    }
    for a in [
        "1", "true", "TRUE", "True", "0", "false", "on", "yes", " 1", "1 ", "", "01",
    ] {
        casos.push(caso_entorno(None, None, None, Some(a)));
    }
    casos.push(caso_entorno(None, None, None, None));
    let mut az = Azar::new(0x5e1ec7a);
    for _ in 0..800 {
        let (p, t) = (numero_azar(&mut az), numero_azar(&mut az));
        let modo = *az.elegir(&["rrf", "replace", "x", ""]);
        let act = *az.elegir(&["1", "true", "0", "", "TRUE"]);
        casos.push(caso_entorno(
            az.chance(85).then_some(p.as_str()),
            az.chance(85).then_some(t.as_str()),
            az.chance(60).then_some(modo),
            az.chance(60).then_some(act),
        ));
    }
    assert!(comparar("entorno", &casos) > 800);
    // D-731 ejercido: hay casos sin equivalente en Rust y se saltan.
    assert!(casos.iter().any(|c| c.propio == SIN_EQUIVALENTE));
}

// ── Texto del documento ────────────────────────────────────────────────────────────────

/// Resultado esperado de Rust en el formato del oraculo (`OK`/`D6` y el texto en hexadecimal).
fn caso_texto(trigger: Option<&str>, lesson: Option<&str>, trunc: Option<usize>) -> (Caso, bool) {
    let t = trigger.unwrap_or("");
    let l = lesson.unwrap_or("");
    let n = trunc.unwrap_or(usize::MAX);
    let propio = texto_documento(t, l, n);
    // El oraculo marca D6 cuando el corte parte una pareja; Rust no lo sabe, asi que el
    // prefijo lo decide la misma condicion sobre unidades UTF-16.
    let unidades: Vec<u16> = l.encode_utf16().collect();
    let partido = n > 0
        && n < unidades.len()
        && (0xd800..=0xdbff).contains(&unidades[n - 1])
        && (0xdc00..=0xdfff).contains(&unidades[n]);
    let etiqueta = if partido { "D6" } else { "OK" };
    (
        Caso {
            linea: format!(
                "T {} {} {}",
                hex_opc(trigger),
                hex_opc(lesson),
                trunc.map_or("inf".to_string(), |n| n.to_string())
            ),
            propio: format!("{etiqueta} {}", hex_codificar(propio.as_bytes())),
        },
        partido,
    )
}

fn texto_azar(az: &mut Azar) -> String {
    const PIEZAS: [&str; 26] = [
        "hola", "mundo", " ", "  ", "\n", "\t", "\r\n", "\u{A0}", "\u{FEFF}", "\u{85}", "\u{2028}",
        "\u{3000}", "ñ", "é", "e\u{301}", "😀", "🚀🔥", "𝔘", "\u{FFFD}", "x", "Ünï", "漢字", ".",
        "\u{200B}", "\u{1680}", "a",
    ];
    let n = az.hasta(14);
    (0..n).map(|_| *az.elegir(&PIEZAS)).collect()
}

#[test]
fn texto_fijos_y_azar() {
    let mut casos = Vec::new();
    let mut partidos = 0;
    let mut tomar = |c: (Caso, bool)| {
        partidos += usize::from(c.1);
        casos.push(c.0);
    };
    for (t, l, n) in [
        (Some("  t "), Some(" l "), Some(900)),
        (Some("t"), Some(""), Some(900)),
        (Some(""), Some(""), Some(900)),
        (None, None, Some(900)),
        (Some("   "), Some("  "), Some(900)),
        (Some("t"), Some("ab  cd"), Some(3)),
        (Some(""), Some("l"), Some(900)),
        (Some("t"), Some("abc"), Some(0)),
        (Some("\u{FEFF} t \u{A0}"), Some("\u{85}l\u{85}"), Some(900)),
        (Some("t"), Some("a😀b"), Some(2)),
        (Some("t"), Some("a😀b"), Some(3)),
        (Some("t"), Some("a  😀b"), Some(4)),
        (Some("t"), Some("😀"), Some(1)),
        (Some("t"), Some("😀😀"), Some(3)),
        (Some("t\nu"), Some("l\nm"), None),
    ] {
        tomar(caso_texto(t, l, n));
    }
    let mut az = Azar::new(0x7ec7_0001);
    for _ in 0..4000 {
        let t = texto_azar(&mut az);
        let l = texto_azar(&mut az) + &texto_azar(&mut az);
        let n = match az.hasta(6) {
            0 => None,
            1 => Some(0),
            _ => Some(az.hasta(40)),
        };
        tomar(caso_texto(
            az.chance(90).then_some(t.as_str()),
            az.chance(90).then_some(l.as_str()),
            n,
        ));
    }
    let total = comparar("texto", &casos);
    assert!(total > 4000);
    // Tiene que haberse ejercitado D-6 de verdad, o la prueba no prueba nada de esa rama.
    assert!(partidos >= 20, "solo {partidos} casos parten un emoji");
}

// ── Reordenacion ───────────────────────────────────────────────────────────────────────

fn bits(valor: f64) -> String {
    format!("{:016x}", valor.to_bits())
}

fn caso_reorden(n: usize, pool: usize, modo: Modo, k: u32, puntuaciones: &[f64]) -> Caso {
    let nombre = match modo {
        Modo::Replace => "replace",
        Modo::Rrf => "rrf",
    };
    let lista: Vec<String> = puntuaciones.iter().map(|p| bits(*p)).collect();
    let ajustes = Ajustes {
        pool,
        modo,
        rrf_k: k,
        ..Ajustes::default()
    };
    let propio = match aplicar_rerank((0..n).collect::<Vec<usize>>(), puntuaciones, &ajustes) {
        Ok(r) => r
            .iter()
            .map(|c| {
                format!(
                    "{}:{}",
                    c.elemento,
                    c.rerank_score.map_or("-".to_string(), bits)
                )
            })
            .collect::<Vec<_>>()
            .join(" "),
        Err(ErrorReranker::PuntuacionesNoCuadran { .. }) => "ERR".to_string(),
        Err(otro) => panic!("error inesperado en un caso comparable: {otro}"),
    };
    Caso {
        linea: format!("R {n} {pool} {nombre} {k} s{}", lista.join(",")),
        propio,
    }
}

/// Puntuaciones al azar: continuas, con muchos empates, con ceros de signo y extremos.
fn puntuaciones_azar(az: &mut Azar, cuantas: usize) -> Vec<f64> {
    let estilo = az.hasta(4);
    (0..cuantas)
        .map(|_| match estilo {
            0 => az.siguiente() as f64 / u64::MAX as f64,
            1 => az.hasta(4) as f64 / 10.0,
            2 => *az.elegir(&[0.0, -0.0, 1.0, 0.5, -1.0, 1e-300, 1e300, -1e300]),
            _ => (az.hasta(2001) as f64 - 1000.0) / 100.0,
        })
        .collect()
}

#[test]
fn reordenacion_fijos_y_azar() {
    let mut casos = vec![
        // Ramas fijas: tramo, cola, desajuste, listas cortas, pool 0 y pool mayor que la lista.
        caso_reorden(5, 3, Modo::Replace, 60, &[0.1, 0.9, 0.5]),
        caso_reorden(5, 3, Modo::Rrf, 60, &[0.1, 0.9, 0.5]),
        caso_reorden(3, 30, Modo::Replace, 60, &[0.5, 0.5, 0.5]),
        caso_reorden(3, 30, Modo::Rrf, 60, &[0.1, 0.5, 0.9]),
        caso_reorden(3, 3, Modo::Replace, 60, &[0.1]),
        caso_reorden(3, 3, Modo::Rrf, 60, &[0.1, 0.2, 0.3, 0.4]),
        caso_reorden(1, 30, Modo::Replace, 60, &[]),
        caso_reorden(1, 30, Modo::Rrf, 60, &[0.3, 0.4]),
        caso_reorden(0, 30, Modo::Replace, 60, &[]),
        caso_reorden(4, 0, Modo::Replace, 60, &[]),
        caso_reorden(4, 0, Modo::Rrf, 60, &[]),
        caso_reorden(4, 0, Modo::Rrf, 60, &[0.1]),
        caso_reorden(2, 1, Modo::Replace, 60, &[0.9]),
        caso_reorden(6, 6, Modo::Rrf, 1, &[0.9, 0.1, 0.8, 0.2, 0.7, 0.3]),
    ];
    let mut az = Azar::new(0x2e04_dec0);
    for _ in 0..6000 {
        let n = az.hasta(40);
        let pool = match az.hasta(5) {
            0 => 0,
            1 => 30,
            2 => n + az.hasta(5),
            _ => az.hasta(n.max(1) + 1),
        };
        let modo = if az.chance(50) {
            Modo::Rrf
        } else {
            Modo::Replace
        };
        let k = *az.elegir(&[1, 2, 10, 60, 100, 1000]);
        let tramo = pool.min(n);
        // Casi siempre la longitud buena; a veces desajustada para cubrir el error.
        let cuantas = if az.chance(92) {
            tramo
        } else {
            az.hasta(tramo + 3)
        };
        let p = puntuaciones_azar(&mut az, cuantas);
        casos.push(caso_reorden(n, pool, modo, k, &p));
    }
    assert!(comparar("reordenacion", &casos) > 6000);
}

/// Divergencia conocida: puntuaciones no finitas y constante RRF 0 se rechazan en Rust.
#[test]
fn divergencias_conocidas_dan_error_tipado() {
    let a = Ajustes::default();
    for malo in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(
            aplicar_rerank(vec![0, 1], &[0.1, malo], &a),
            Err(ErrorReranker::PuntuacionNoFinita { indice: 1 })
        );
    }
    let cero = Ajustes {
        modo: Modo::Rrf,
        rrf_k: 0,
        ..a
    };
    assert_eq!(
        aplicar_rerank(vec![0, 1], &[0.1, 0.2], &cero),
        Err(ErrorReranker::ConstanteRrfInvalida)
    );
    // Con una sola pieza no hay nada que validar, como en Node.
    assert!(aplicar_rerank(vec![0], &[f64::NAN], &a).is_ok());
}
