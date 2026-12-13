//! Prueba DIFERENCIAL de `engram evaluar` contra `bin/eval.js` de Node (casos de
//! `tests/datos/gen_consola.mjs`): golden y corpus congelado sintéticos, cada opción, líneas base
//! (congelar, comparar limpia y con regresión), golden ausente o mal formado y argumentos
//! inválidos. Se compara salida, código, los ficheros que deja `tests/fixtures/` y el estado de la
//! base cuando el caso la abre en vivo.
//!
//! Causa raíz de las tolerancias: el nDCG usa `log2`, que en Node sale de V8 y aquí de la libm;
//! pueden diferir en el último bit, y tras redondear a 3 decimales una cifra puede caer en el
//! decimal vecino. El texto humano se compara exacto (si algún día una cifra salta, la prueba lo
//! dirá con su línea); el JSON (salida y línea base) se compara por estructura con tolerancia de
//! un redondeo.
//!
//! Divergencias deliberadas (D-270 a D-279 de MIGRACION.md) que la prueba fija aparte: un golden
//! con un caso sin `query` de texto o con ids no enteros es un error de uso (Node seguía con
//! basura: embebía el texto `undefined` o puntuaba cero); y los fallos que en Node son una
//! excepción con traza (JSON roto en el golden o en la línea base, `--db` inexistente) salen con
//! el mismo código 1 pero con un mensaje legible.

use std::fs;
use std::path::{Path, PathBuf};

use super::ejecutar;
use crate::almacen::consola::banco::{estado_de, igual, Banco, Caso};
use crate::almacen::consola::marcadores::Marcadores;
use crate::almacen::consola::Entorno;
use crate::almacen::diferencial::estado::{diferencias, Estado};
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::colores::Paleta;
use crate::config::Config;
use crate::herramientas::diferencial::dobles::{EmbebedorSintetico, RerankerSintetico};
use crate::json::{leer, Valor};
use crate::reranker::proveedor::{Puntuador, SinReranker};

/// Margen de un redondeo a 3 decimales (ver la cabecera).
const TOLERANCIA: f64 = 1.5e-3;

/// Carpeta de trabajo de un caso que SOLO se borra si la prueba pasa: una prueba que falla deja
/// su raíz y sus ficheros para inspeccionarlos (la `Carpeta` común borra siempre).
struct LimpiezaAlPasar(PathBuf);

impl LimpiezaAlPasar {
    fn nueva(nombre: &str) -> LimpiezaAlPasar {
        let d = std::env::temp_dir().join(format!(
            "engram-evaluar-{}-{}",
            std::process::id(),
            nombre.replace(|c: char| !c.is_ascii_alphanumeric(), "-")
        ));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).expect("carpeta de trabajo");
        LimpiezaAlPasar(d)
    }
}

impl Drop for LimpiezaAlPasar {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

/// Lo que da una ejecución.
struct Corrida {
    codigo: i32,
    stdout: String,
    stderr: String,
}

/// Ejecuta `evaluar` con la raíz de repositorio `raiz` (su `data/` es la carpeta de datos del
/// entorno, de donde la orden deduce `tests/fixtures/`) y, si lo hay, `por_defecto` como base
/// «viva».
fn correr(
    reranker: &dyn Puntuador,
    args: &[String],
    env: &[(String, String)],
    raiz: &Path,
    por_defecto: Option<&Path>,
    reloj: i64,
) -> Corrida {
    fijar_reloj(reloj);
    let config = Config::desde_pares(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let ruta_por_defecto = || {
        por_defecto
            .map(Path::to_path_buf)
            .ok_or_else(|| "ruta por defecto".to_owned())
    };
    let vivo = |_: &Path| false;
    let datos = || Some(raiz.join("data"));
    let entorno = Entorno {
        config: &config,
        paleta: Paleta::SIN_COLOR,
        ruta_por_defecto: &ruta_por_defecto,
        demonio_vivo: &vivo,
        dir_datos: &datos,
        reloj: reloj_del_arnes,
        zona: crate::compat_js::ZonaHoraria::Fija { minutos: 120 },
        umbrales_organicos: &|| None,
        documentos: &EmbebedorSintetico,
        consultas: &EmbebedorSintetico,
        ttl_handoff_ms: 14.0 * 86_400_000.0,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let codigo = ejecutar(args, &entorno, reranker, &mut out, &mut err);
    Corrida {
        codigo,
        stdout: String::from_utf8(out).expect("stdout en UTF-8"),
        stderr: String::from_utf8(err).expect("stderr en UTF-8"),
    }
}

/// Compara dos JSON por estructura; los números, con [`TOLERANCIA`].
fn json_igual(ruta: &str, a: &Valor, b: &Valor) -> Result<(), String> {
    match (a, b) {
        (Valor::Numero(x), Valor::Numero(y)) if (x - y).abs() <= TOLERANCIA => Ok(()),
        (Valor::Lista(x), Valor::Lista(y)) if x.len() == y.len() => x
            .iter()
            .zip(y)
            .enumerate()
            .try_for_each(|(i, (p, q))| json_igual(&format!("{ruta}[{i}]"), p, q)),
        (Valor::Objeto(x), Valor::Objeto(y)) => {
            let (kx, ky): (Vec<&str>, Vec<&str>) = (
                x.iter().map(|(k, _)| k).collect(),
                y.iter().map(|(k, _)| k).collect(),
            );
            if kx != ky {
                return Err(format!("{ruta}: claves {kx:?} frente a {ky:?}"));
            }
            x.iter().try_for_each(|(k, v)| {
                let otro = y.obtener(k).ok_or_else(|| format!("{ruta}.{k}: falta"))?;
                json_igual(&format!("{ruta}.{k}"), v, otro)
            })
        }
        (p, q) if p == q => Ok(()),
        (p, q) => Err(format!("{ruta}: {p:?} frente a {q:?}")),
    }
}

/// Compara dos textos que deben ser el mismo JSON (con tolerancia numérica).
fn texto_json_igual(etiqueta: &str, rust: &str, node: &str) {
    let (a, b) = (
        leer(rust).unwrap_or_else(|e| panic!("{etiqueta}: el JSON de Rust no se lee: {e:?}")),
        leer(node).unwrap_or_else(|e| panic!("{etiqueta}: el JSON de Node no se lee: {e:?}")),
    );
    if let Err(d) = json_igual("$", &a, &b) {
        panic!("{etiqueta}: difiere {d}");
    }
}

/// Prepara la raíz del caso: golden, líneas base y corpus congelado que Node tenía, y devuelve
/// (raíz, ruta de la base del caso si la lleva).
fn preparar(
    banco: &Banco,
    c: &Caso,
    trabajo: &Path,
) -> (
    PathBuf,
    Option<(crate::almacen::pruebas_comunes::Carpeta, PathBuf)>,
) {
    let raiz = trabajo.join("raiz");
    let fixtures = raiz.join("tests").join("fixtures");
    fs::create_dir_all(&fixtures).expect("fixtures");
    fs::create_dir_all(raiz.join("data")).expect("data");
    for (ruta, contenido, _) in &c.archivos {
        // Los `fixtures/<f>` cuelgan de `tests/fixtures/`; el resto (el GGUF vacío que Node exige
        // para arrancar su reranker sintético) no le hace falta a Rust, que recibe el suyo inyectado.
        let Some(nombre) = ruta.strip_prefix("fixtures/") else {
            continue;
        };
        fs::write(fixtures.join(nombre), contenido).expect("fixture");
    }
    let base = c.base.as_deref().map(|n| banco.montar_base(n));
    if let (Some(nombre), Some((_, ruta))) = (&c.corpus_congelado, &base) {
        fs::copy(ruta, fixtures.join(nombre)).expect("corpus congelado");
    }
    (raiz, base)
}

/// Casos que en Node son una excepción con traza y aquí un error legible (mismo código).
fn es_fallo_de_node(c: &Caso) -> bool {
    c.stderr.trim() == "@@traza"
}

/// Errores de uso que Node cuenta con un mensaje propio: Rust dice el mismo motivo, dentro de la
/// forma uniforme de `crate::argumentos` (D-670: `engram evaluar: <motivo>` más la línea que
/// remite a la ayuda).
const USO_CON_EL_MENSAJE_DE_NODE: [&str; 9] = [
    "evaluar-barrido-con-hook",
    "evaluar-barrido-con-baseline",
    "evaluar-barrido-valor-fuera",
    "evaluar-rerank-pool-cero",
    "evaluar-rerank-trunc-texto",
    "evaluar-rerank-modo-invalido",
    "evaluar-modo-invalido",
    "evaluar-banco-invalido",
    "evaluar-fetch-cero",
];

/// Errores de uso en que Node seguía con un valor ausente (`undefined`) o negativo y Rust lo
/// rechaza en la lectura de argumentos: mismo código, motivo propio.
const USO_CON_OTRO_MOTIVO: [&str; 2] = ["evaluar-barrido-objetivo-malo", "evaluar-banco-sin-valor"];

/// Casos que Rust trata a propósito de otra forma, con el código que dan (ver la cabecera): el
/// golden con basura es un error de uso (2), lo desconocido y el valor ausente también (D-670) y la base inexistente sale con el 3 de la casa en vez
/// de la excepción de Node.
fn divergencia_deliberada(nombre: &str) -> Option<i32> {
    match nombre {
        "evaluar-golden-sin-query" | "evaluar-golden-ids-no-enteros" => Some(1),
        "evaluar-db-inexistente" => Some(3),
        // D-670: lo desconocido y el valor ausente son errores de uso (2) en todas las órdenes;
        // Node ignoraba la opción y seguía con el defecto.
        "evaluar-argumento-desconocido-se-ignora" | "evaluar-modo-sin-valor" => Some(2),
        _ => None,
    }
}

#[test]
fn evaluar_da_lo_mismo_que_eval_js() {
    let banco = Banco::cargar();
    for c in banco.casos("evaluar") {
        let trabajo = LimpiezaAlPasar::nueva(&c.nombre);
        let (raiz, base) = preparar(&banco, &c, &trabajo.0);
        let dir = trabajo.0.join("dir");
        let ruta_base = base.as_ref().map(|(_, r)| r.clone());
        let args: Vec<String> = c
            .args
            .iter()
            .map(|a| match a.as_str() {
                "@@base" => ruta_base
                    .as_ref()
                    .expect("el caso pide @@base sin base")
                    .display()
                    .to_string(),
                otro if otro.starts_with('@') => dir.join(&otro[1..]).display().to_string(),
                otro => otro.to_owned(),
            })
            .collect();
        // Con `--rerank` el oráculo corre el reranker de Node con un modelo sintético calculable;
        // aquí va su gemelo.
        let reranker: &dyn Puntuador = if c.args.iter().any(|a| a == "--rerank") {
            &RerankerSintetico
        } else {
            &SinReranker
        };
        let r = correr(
            reranker,
            &args,
            &c.env,
            &raiz,
            ruta_base.as_deref(),
            c.reloj,
        );

        if let Some(esperado) = divergencia_deliberada(&c.nombre) {
            assert_eq!(
                r.codigo, esperado,
                "{}: stdout: {}; stderr: {}",
                c.nombre, r.stdout, r.stderr
            );
            if esperado == 2 {
                crate::argumentos::pruebas::comprobar_forma(
                    &c.nombre, esperado, &r.stdout, &r.stderr,
                );
            }
            continue;
        }
        assert_eq!(
            r.codigo, c.codigo,
            "{}: código; stderr: {}",
            c.nombre, r.stderr
        );
        // El rótulo del corpus lleva el nombre del fichero de la base: el de Node es el del caso.
        let nombre_node = format!("caso-{}.db", c.nombre);
        let mut marcadores = Marcadores::nuevos()
            .con_ruta("@@raiz", &raiz)
            .con_ruta("@@dir", &dir)
            .con_ruta("@@tmp", &trabajo.0);
        if let Some(r) = &ruta_base {
            marcadores = marcadores.con_ruta("@@base", r);
        }
        let como_node = |t: &str| {
            let t = marcadores.marcar(t);
            match &ruta_base {
                Some(r) => t.replace(
                    &r.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    &nombre_node,
                ),
                None => t,
            }
        };
        let (stdout, stderr) = (como_node(&r.stdout), como_node(&r.stderr));
        let ayuda = c.nombre.contains("ayuda");
        let uso_de_node = USO_CON_EL_MENSAJE_DE_NODE.contains(&c.nombre.as_str());
        let uso_propio = USO_CON_OTRO_MOTIVO.contains(&c.nombre.as_str());
        if uso_de_node || uso_propio {
            crate::argumentos::pruebas::comprobar_forma(&c.nombre, r.codigo, &stdout, &stderr);
            if uso_de_node {
                assert!(
                    stderr.contains(c.stderr.trim_end()),
                    "{}: falta el motivo de Node en: {stderr}",
                    c.nombre
                );
            }
        } else if ayuda {
            // El texto de la ayuda es de cada orden: solo consta que lista las opciones comunes.
            assert!(
                stdout.contains("engram evaluar") && stdout.contains("--adaptive-sweep"),
                "{}: sin ayuda: {stdout}",
                c.nombre
            );
        } else if c.args.iter().any(|a| a == "--json") && c.codigo == 0 {
            texto_json_igual(&format!("{}: stdout", c.nombre), &stdout, &c.stdout);
        } else {
            igual(&format!("{}: stdout", c.nombre), &stdout, &c.stdout);
        }
        if c.codigo != 0 && !es_fallo_de_node(&c) && !uso_de_node && !uso_propio {
            igual(&format!("{}: stderr", c.nombre), &stderr, &c.stderr);
        }
        comprobar_fixtures(&c, &raiz);
        if let (Some(estado), Some(ruta)) = (&c.estado, &ruta_base) {
            let node = Estado::de_json(estado).expect("estado de Node");
            let d = diferencias(&node, &estado_de(ruta));
            assert!(d.is_empty(), "{}: estado distinto: {d:?}", c.nombre);
        }
    }
}

/// Los ficheros que deja `tests/fixtures/` coinciden con los de Node: mismos nombres y, salvo en
/// las bases, mismo contenido (los JSON con la tolerancia de siempre). Sin excepción para los
/// `-wal`/`-shm`: el corpus del banco se copia sin abrirlo en sitio, como en Node, y un lateral
/// junto a él sería un fichero nuevo en un árbol versionado.
fn comprobar_fixtures(c: &Caso, raiz: &Path) {
    let carpeta = raiz.join("tests").join("fixtures");
    let mut rust: Vec<String> = fs::read_dir(&carpeta)
        .expect("fixtures")
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect();
    rust.sort();
    let node: Vec<&str> = c.fixtures_tras.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(rust, node, "{}: ficheros de fixtures", c.nombre);
    for (nombre, contenido) in &c.fixtures_tras {
        let Some(esperado) = contenido else { continue };
        let mio = fs::read_to_string(carpeta.join(nombre)).expect("fixture legible");
        // Un fixture que no es JSON (la línea base rota del caso) debe quedar intacto, byte a byte.
        if nombre.ends_with(".json") && leer(esperado).is_ok() {
            texto_json_igual(&format!("{}: {nombre}", c.nombre), &mio, esperado);
        } else {
            igual(&format!("{}: {nombre}", c.nombre), &mio, esperado);
        }
    }
}

/// Una raíz de trabajo con golden y base sintéticos (los del caso `defecto` del oráculo): ahí
/// corren las pruebas de lo que Node hacía contra un modelo o un corpus vivo reales y el oráculo
/// no puede reproducir (`--snapshot-corpus`, `--rerank`, `--ci`).
fn raiz_de_ejemplo(nombre: &str) -> (LimpiezaAlPasar, PathBuf, PathBuf, Vec<String>) {
    let banco = Banco::cargar();
    let caso = banco
        .casos("evaluar")
        .into_iter()
        .find(|c| c.nombre == "evaluar-congelar")
        .expect("el caso de ejemplo");
    let trabajo = LimpiezaAlPasar::nueva(nombre);
    let (raiz, base) = preparar(&banco, &caso, &trabajo.0);
    let (_carpeta, ruta) = base.expect("el caso lleva base");
    // La base vive en una carpeta que se borra al soltar `_carpeta`: se copia a la raíz.
    let propia = trabajo.0.join("viva.db");
    fs::copy(&ruta, &propia).expect("copia de la base");
    (
        trabajo,
        raiz,
        propia,
        caso.env.iter().map(|(k, v)| format!("{k}={v}")).collect(),
    )
}

#[test]
fn snapshot_corpus_congela_la_base_viva_y_el_eval_la_usa_despues() {
    let (_t, raiz, viva, _) = raiz_de_ejemplo("instantanea");
    let fixture = raiz.join("tests").join("fixtures").join("eval-corpus.db");
    fs::remove_file(&fixture).expect("el ejemplo trae corpus congelado");
    let r = correr(
        &SinReranker,
        &["--snapshot-corpus".to_owned()],
        &[],
        &raiz,
        Some(&viva),
        1_780_000_000_000,
    );
    assert_eq!(r.codigo, 0, "{}", r.stderr);
    assert!(r.stdout.contains("congelado en"), "{}", r.stdout);
    assert!(fixture.exists(), "no se creó el fixture");
    // Una segunda vez NO falla por el fixture ya existente (lo retira y lo rehace).
    let otra = correr(
        &SinReranker,
        &["--snapshot-corpus".to_owned()],
        &[],
        &raiz,
        Some(&viva),
        1_780_000_000_000,
    );
    assert_eq!(otra.codigo, 0, "{}", otra.stderr);
    // Y el eval corre contra el fixture, sin tocar la base viva.
    let medida = correr(&SinReranker, &[], &[], &raiz, None, 1_780_000_000_000);
    assert_eq!(medida.codigo, 0, "{}", medida.stderr);
    assert!(
        medida.stdout.contains("corpus: fixture (eval-corpus.db)"),
        "{}",
        medida.stdout
    );
}

#[test]
fn snapshot_corpus_sin_base_viva_sale_con_3() {
    let (_t, raiz, _, _) = raiz_de_ejemplo("instantanea-sin-base");
    let r = correr(
        &SinReranker,
        &["--snapshot-corpus".to_owned()],
        &[],
        &raiz,
        None,
        0,
    );
    assert_eq!(r.codigo, 3, "{}", r.stderr);
}

#[test]
fn el_intervalo_de_confianza_es_reproducible() {
    let (_t, raiz, _, _) = raiz_de_ejemplo("ci");
    let args = ["--ci".to_owned(), "50".to_owned(), "--json".to_owned()];
    let a = correr(&SinReranker, &args, &[], &raiz, None, 0);
    let b = correr(&SinReranker, &args, &[], &raiz, None, 0);
    assert_eq!(a.codigo, 0, "{}", a.stderr);
    assert_eq!(a.stdout, b.stdout, "el bootstrap lleva semilla fija");
    assert!(a.stdout.contains("ci"), "{}", a.stdout);
}

#[test]
fn rerank_sin_modelo_falla_y_con_modelo_cambia_el_orden_sin_romper() {
    let (_t, raiz, _, _) = raiz_de_ejemplo("rerank");
    let args = ["--rerank".to_owned()];
    // Sin reranker disponible la medición NO sigue en silencio sin él (sería medir otra cosa).
    let sin = correr(&SinReranker, &args, &[], &raiz, None, 0);
    assert_ne!(sin.codigo, 0, "{}", sin.stdout);
    let con = correr(&RerankerSintetico, &args, &[], &raiz, None, 0);
    assert_eq!(con.codigo, 0, "{}", con.stderr);
    let sin_rerank = correr(&SinReranker, &[], &[], &raiz, None, 0);
    assert_ne!(
        con.stdout, sin_rerank.stdout,
        "el reranker no reordenó nada"
    );
}

/// Nombre y contenido de cada fichero de una carpeta, ordenados por nombre.
fn foto_de(carpeta: &Path) -> Vec<(String, Vec<u8>)> {
    let mut foto: Vec<(String, Vec<u8>)> = fs::read_dir(carpeta)
        .expect("carpeta legible")
        .map(|e| {
            let e = e.expect("entrada");
            let contenido = fs::read(e.path()).expect("fichero legible");
            (e.file_name().to_string_lossy().into_owned(), contenido)
        })
        .collect();
    foto.sort();
    foto
}

/// `engram evaluar` sobre el banco versionado del repositorio (sintético): se mide sobre una copia de sus bytes y
/// `tests/fixtures/` queda igual byte a byte (o sea, `git status` del banco no cambia). Antes lo
/// abría en sitio: dejaba `-wal`/`-shm` junto al fichero versionado y, con el corpus de la 0.6.5
/// de entonces, fallaba con «no such column: type» (D-727). El embebedor es el sintético: aquí no se
/// juzgan las cifras, sino que la medición termina y no toca el banco.
#[test]
fn evaluar_sobre_el_banco_versionado_no_toca_tests_fixtures() {
    let raiz = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("raíz del repositorio")
        .to_path_buf();
    let fixtures = raiz.join("tests").join("fixtures");
    assert!(
        fixtures.join("eval-corpus.db").is_file(),
        "falta el corpus del banco"
    );
    let antes = foto_de(&fixtures);
    let args: Vec<String> = vec!["--json".to_owned()];
    let r = correr(&SinReranker, &args, &[], &raiz, None, 1_765_000_000_000);
    let despues = foto_de(&fixtures);
    assert_eq!(r.codigo, 0, "stdout: {}; stderr: {}", r.stdout, r.stderr);
    assert!(
        leer(&r.stdout).is_ok_and(|v| v.campo("aggregate").is_some()),
        "{}",
        r.stdout
    );
    let nombres = |f: &[(String, Vec<u8>)]| f.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(
        nombres(&antes),
        nombres(&despues),
        "ficheros nuevos en tests/fixtures"
    );
    assert!(antes == despues, "un fichero de tests/fixtures cambió");
}
