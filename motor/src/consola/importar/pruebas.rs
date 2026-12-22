//! Prueba DIFERENCIAL de `engram importar` contra `bin/import.js` de Node (casos de
//! `tests/datos/gen_consola.mjs`): las tres fuentes con sus rarezas, la deduplicación, el saneado,
//! la escritura con `--apply` (estado de las tablas después) y los errores de uso.
//!
//! Los ficheros de cada caso se recrean en una carpeta temporal propia; las rutas de Node
//! (la carpeta de su caso) se sustituyen por las de Rust en lo que imprimió. Cambian de nombre las
//! opciones (`--from-md` a `--desde-md`, `--threshold` a `--umbral`).
//! Donde el texto es de cada implementación (ayuda, errores de uso, el mensaje del analizador de
//! JSON de V8 o del embebedor) se compara el código de salida y, en los que cambian el corpus, el
//! estado.

use std::path::Path;

use super::{ejecutar, memoria_nueva, Fuente};
use crate::almacen::consola::banco::{con_config_de_prueba, estado_de, Banco, Caso};
use crate::almacen::consola::marcadores::Marcadores;
use crate::almacen::diferencial::estado::{diferencias, Estado};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::config::Config;
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::herramientas::SinEmbebedor;
use crate::json::leer;

/// Casos en que Rust sale con otro código que Node A PROPÓSITO (D-620): con `--aplicar` Node sale
/// con 0 aunque una inserción falle; Rust sale con 3. Pares `(caso, código de Rust)`; el de Node
/// sigue siendo el del oráculo y se comprueba que es distinto del declarado.
const CODIGOS_DIVERGENTES: [(&str, i32); 2] = [
    ("importar-json-aplicar", 3),
    ("importar-json-aplicar-dos-veces", 3),
];

/// Casos de los que solo se compara el código (y el estado): su texto es propio de cada lado.
const SOLO_CODIGO: [&str; 14] = [
    "importar-sin-argumentos",
    "importar-ayuda",
    "importar-ayuda-corta",
    "importar-argumento-desconocido",
    "importar-md-sin-ruta",
    "importar-json-sin-ruta",
    "importar-umbral-fuera",
    "importar-umbral-texto",
    "importar-umbral-sin-valor",
    "importar-json-roto",
    "importar-md-falla-el-embebedor",
    "importar-json-no-es-array",
    "importar-sin-ruta-x",
    "importar-sin-ruta-y",
];

/// Los argumentos de Node en los de Rust, con las rutas `@x` bajo `dir` y la base.
fn args_de(c: &Caso, dir: &Path, ruta: &Path) -> Vec<String> {
    let mut v: Vec<String> = c
        .args
        .iter()
        .map(|a| match a.as_str() {
            "--from-claude" => "--desde-claude".to_owned(),
            "--from-md" => "--desde-md".to_owned(),
            "--from-json" => "--desde-json".to_owned(),
            "--threshold" => "--umbral".to_owned(),
            "--help" => "--ayuda".to_owned(),
            otro => match otro.strip_prefix('@') {
                // El script de Node une con `path.join`, que normaliza las barras al separador de la
                // plataforma; la ruta sale impresa en el informe, así que se replica esa forma.
                Some(r) => dir
                    .join(r.replace('/', std::path::MAIN_SEPARATOR_STR))
                    .display()
                    .to_string(),
                None => otro.to_owned(),
            },
        })
        .collect();
    v.push("--db".to_owned());
    v.push(ruta.display().to_string());
    v
}

/// Crea los ficheros del caso bajo `dir` (el directorio personal es `dir/hogar`).
fn materializar(c: &Caso, dir: &Path) {
    std::fs::create_dir_all(dir.join("hogar")).unwrap();
    for (ruta, contenido, _) in &c.archivos {
        let destino = dir.join(ruta);
        std::fs::create_dir_all(destino.parent().unwrap()).unwrap();
        std::fs::write(destino, contenido).unwrap();
    }
}

fn correr(c: &Caso, args: &[String], dir: &Path) -> (i32, String, String) {
    let hogar = dir.join("hogar").display().to_string();
    // El directorio personal sale de `USERPROFILE` en Windows y de `HOME` en el resto.
    let config = Config::desde_pares([("USERPROFILE", hogar.as_str()), ("HOME", hogar.as_str())]);
    con_config_de_prueba(
        &config,
        c.reloj,
        &EmbebedorSintetico,
        &SinEmbebedor,
        |e, o, r| ejecutar(args, e, o, r),
    )
}

#[test]
fn importar_da_lo_mismo_que_import_js() {
    let banco = Banco::cargar();
    let casos = banco.casos("importar");
    assert!(casos.len() >= 40, "faltan casos de import.js");
    for c in casos {
        let (carpeta, ruta) = banco.montar_base(c.base.as_deref().unwrap());
        let dir = carpeta.fichero("caso");
        materializar(&c, &dir);
        let (codigo, out, err) = correr(&c, &args_de(&c, &dir, &ruta), &dir);
        let esperado = match CODIGOS_DIVERGENTES.iter().find(|(n, _)| *n == c.nombre) {
            Some((_, rust)) => {
                assert_ne!(c.codigo, *rust, "{}: ya no diverge, quítalo", c.nombre);
                *rust
            }
            None => c.codigo,
        };
        assert_eq!(codigo, esperado, "{}: código\n{out}\n{err}", c.nombre);
        if !SOLO_CODIGO.contains(&c.nombre.as_str()) {
            let marcadores = Marcadores::nuevos()
                .con_ruta("@@base", &ruta)
                .con_ruta("@@dir", &dir)
                .con_ruta("@@tmp", carpeta.ruta());
            assert_eq!(marcadores.marcar(&out), c.stdout, "{}: stdout", c.nombre);
            assert_eq!(marcadores.marcar(&err), c.stderr, "{}: stderr", c.nombre);
        }
        if let Some(e) = &c.estado {
            let node = Estado::de_json(e).unwrap();
            // Node lee el estado REABRIENDO la base (`openDatabase` pasa en cada apertura los `type`
            // nulos a `'memory'`, `db.js:538`); el alta de Rust ya escribe `'memory'` (D-728), así
            // que se compara tal cual.
            let d = diferencias(&node, &estado_de(&ruta));
            assert!(d.is_empty(), "{}: estado distinto: {d:?}", c.nombre);
        }
    }
}

#[test]
fn lo_oculto_sigue_oculto_en_un_corpus_trasladado() {
    let visibilidad = |v: &str| {
        let c = leer(&format!(r#"{{"trigger":"t","lesson":"l"{v}}}"#)).unwrap();
        let fuente = Fuente::Json("x".to_owned());
        memoria_nueva(c.como_objeto().unwrap(), &[], &fuente)
            .unwrap()
            .visibility
    };
    assert_eq!(
        visibilidad(r#","visibility":"private""#).as_deref(),
        Some("private")
    );
    assert_eq!(
        visibilidad(r#","visibility":7"#).as_deref(),
        Some("private")
    );
    for compartida in ["", r#","visibility":null"#, r#","visibility":"team""#] {
        assert_eq!(visibilidad(compartida), None, "{compartida}");
    }
}

#[test]
fn importar_con_una_base_ausente_sale_con_3_sin_crearla_pero_sin_candidatas_no_la_pide() {
    let banco = Banco::cargar();
    let c = banco
        .casos("importar")
        .into_iter()
        .find(|c| c.nombre == "importar-json")
        .unwrap();
    let carpeta = Carpeta::nueva();
    let dir = carpeta.fichero("caso");
    materializar(&c, &dir);
    let falsa = carpeta.fichero("no-existe.db");
    let (codigo, _, err) = correr(&c, &args_de(&c, &dir, &falsa), &dir);
    assert_eq!(codigo, 3, "{err}");
    assert!(!falsa.exists());
    // Sin candidatas Node ni abre la base: sale con 0 aunque no exista.
    let vacio = banco
        .casos("importar")
        .into_iter()
        .find(|c| c.nombre == "importar-json-vacio")
        .unwrap();
    let carpeta = Carpeta::nueva();
    let dir = carpeta.fichero("caso");
    materializar(&vacio, &dir);
    let falsa = carpeta.fichero("no-existe.db");
    let (codigo, out, _) = correr(&vacio, &args_de(&vacio, &dir, &falsa), &dir);
    assert_eq!(codigo, 0);
    assert!(out.contains("No se han encontrado candidatas"));
    assert!(!falsa.exists());
}

#[test]
fn importar_sin_embebedor_falla_con_3_sin_tocar_nada() {
    let banco = Banco::cargar();
    let c = banco
        .casos("importar")
        .into_iter()
        .find(|c| c.nombre == "importar-json-aplicar")
        .unwrap();
    let (carpeta, ruta) = banco.montar_base("distintos");
    let dir = carpeta.fichero("caso");
    materializar(&c, &dir);
    let antes = estado_de(&ruta);
    let args = args_de(&c, &dir, &ruta);
    let config = Config::desde_pares::<[(&str, &str); 0], &str, &str>([]);
    let (codigo, _, err) =
        con_config_de_prueba(&config, c.reloj, &SinEmbebedor, &SinEmbebedor, |e, o, r| {
            ejecutar(&args, e, o, r)
        });
    assert_eq!(codigo, 3, "{err}");
    assert!(err.contains("[import] error:"), "{err}");
    assert!(diferencias(&antes, &estado_de(&ruta)).is_empty());
}

/// Regresión: si una inserción de `--aplicar` falla, la orden sale con 3 (antes, 0 como Node) y
/// el resto de nuevas se intentan igualmente.
#[test]
fn una_insercion_fallida_con_aplicar_sale_con_3() {
    let banco = Banco::cargar();
    let c = banco
        .casos("importar")
        .into_iter()
        .find(|c| c.nombre == "importar-json-aplicar")
        .unwrap();
    let (carpeta, ruta) = banco.montar_base("distintos");
    let dir = carpeta.fichero("caso");
    materializar(&c, &dir);
    // Un disparador hace fallar toda alta: simula un fallo del disco o de la base a mitad.
    let conexion = crate::almacen::pruebas_comunes::abrir(&ruta);
    conexion
        .preparar("CREATE TRIGGER falla_alta BEFORE INSERT ON memories BEGIN SELECT RAISE(ABORT, 'fallo simulado'); END")
        .and_then(|mut s| s.ejecutar(&[]))
        .expect("crea el disparador");
    drop(conexion);
    let (codigo, out, err) = correr(&c, &args_de(&c, &dir, &ruta), &dir);
    assert_eq!(codigo, 3, "{out}\n{err}");
    assert!(err.contains("[import] error insertando"), "{err}");
    assert!(!out.contains("Insertadas 6 de 6"), "{out}");
}
