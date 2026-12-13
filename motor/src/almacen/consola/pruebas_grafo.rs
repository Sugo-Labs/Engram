//! Prueba DIFERENCIAL de `engram almacen grafo` contra `bin/refresh-pmi.js` y
//! `bin/refresh-semantic-edges.js` de Node (casos de `tests/datos/gen_consola.mjs`): salida,
//! código y estado de las tablas después, sobre bases vacía y con datos.
//!
//! Dos diferencias de Node que NO se reproducen a propósito (D-125): su `--dry-run` escribe de
//! verdad y sus errores salen con código 0. Por eso la simulación se compara contra la base
//! ORIGINAL (no debe cambiar nada), no contra el estado que dejó Node.

use std::path::{Path, PathBuf};

use super::{ejecutar_con, Entorno};
use crate::almacen::consola::banco::{igual, Banco, Caso};
use crate::almacen::diferencial::estado::{diferencias, Estado};
use crate::almacen::diferencial::jugador::{fijar_reloj, reloj_del_arnes};
use crate::almacen::pruebas_comunes::Carpeta;
use crate::almacen::{Almacen, ModoAlmacen, Opciones};
use crate::colores::Paleta;
use crate::json;

/// Argumentos de Node a los de Rust: el script elige la parte y los nombres cambian de idioma.
fn traducir(caso: &Caso, db: &Path) -> Vec<String> {
    let pmi = caso.nombre.starts_with("pmi");
    let mut v = vec![if pmi { "pmi" } else { "semantico" }.to_owned()];
    for a in &caso.args {
        v.push(match a.as_str() {
            "--dry-run" => "--simular".to_owned(),
            "--quiet" => "--silencio".to_owned(),
            "--threshold" => "--umbral".to_owned(),
            "--max-per-node" => "--max-por-nodo".to_owned(),
            otro => otro.replace("--threshold=", "--umbral="),
        });
    }
    v.push("--db".to_owned());
    v.push(db.to_str().unwrap().to_owned());
    v
}

/// Ejecuta la orden con reloj fijo y una carpeta de datos con los anclajes del caso.
fn correr(args: &[String], caso: &Caso, datos: &Carpeta) -> (i32, String, String) {
    fijar_reloj(caso.reloj);
    let dir = datos.fichero("data");
    let por_defecto = || Err::<PathBuf, String>("la ruta por defecto no debe usarse".to_owned());
    let vivo = |_: &Path| false;
    let dir_datos = || Some(dir.clone());
    let entorno = Entorno {
        config: &crate::config::Config::desde_pares::<[(&str, &str); 0], &str, &str>([]),
        paleta: Paleta::SIN_COLOR,
        ruta_por_defecto: &por_defecto,
        demonio_vivo: &vivo,
        dir_datos: &dir_datos,
        reloj: reloj_del_arnes,
        zona: crate::compat_js::ZonaHoraria::Fija { minutos: 120 },
        umbrales_organicos: &|| None,
        documentos: &crate::herramientas::SinEmbebedor,
        consultas: &crate::herramientas::SinEmbebedor,
        ttl_handoff_ms: 14.0 * 86_400_000.0,
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let c = ejecutar_con(
        &["grafo".to_owned()]
            .into_iter()
            .chain(args.iter().cloned())
            .collect::<Vec<_>>(),
        &entorno,
        &mut out,
        &mut err,
    );
    (
        c,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

fn estado_de(ruta: &Path) -> Estado {
    let mut o = Opciones::nuevas(ruta);
    o.modo = ModoAlmacen::SoloLectura;
    let (a, _) = Almacen::abrir(o).unwrap();
    Estado::de_almacen(&a).unwrap()
}

/// Carpeta de datos con los anclajes del caso (si los lleva).
fn carpeta_datos(caso: &Caso) -> Carpeta {
    let d = Carpeta::nueva();
    if let Some(a) = &caso.anclajes {
        std::fs::create_dir_all(d.fichero("data")).unwrap();
        std::fs::write(d.fichero("data/anchors-qwen-gguf.default.json"), a).unwrap();
    }
    d
}

#[test]
fn grafo_da_lo_mismo_que_refresh_pmi_y_refresh_semantic_edges() {
    let banco = Banco::cargar();
    for c in banco.casos("grafo") {
        let base = c.base.as_deref().unwrap();
        let (_carpeta, ruta) = banco.montar_base(base);
        let original = estado_de(&ruta);
        let datos = carpeta_datos(&c);
        let (codigo, out, err) = correr(&traducir(&c, &ruta), &c, &datos);
        assert_eq!(codigo, c.codigo, "{}: código; stderr: {err}", c.nombre);
        // Node no silencia nada más que con `--quiet`: stdout idéntico, stderr vacío.
        igual(&format!("{}: stdout", c.nombre), &out, &c.stdout);
        assert_eq!(err, "", "{}: stderr", c.nombre);
        let rust = estado_de(&ruta);
        if c.args.iter().any(|a| a == "--dry-run") {
            // D-125: la simulación de Rust no escribe; el de Node sí lo hacía.
            let d = diferencias(&original, &rust);
            assert!(d.is_empty(), "{}: la simulación escribió: {d:?}", c.nombre);
            continue;
        }
        let node = Estado::de_json(c.estado.as_ref().unwrap()).unwrap();
        let d = diferencias(&node, &rust);
        assert!(d.is_empty(), "{}: estado distinto: {d:?}", c.nombre);
    }
}

#[test]
fn grafo_sin_selector_hace_pmi_y_luego_semantico() {
    let banco = Banco::cargar();
    let casos = banco.casos("grafo");
    let busca = |n: &str| casos.iter().find(|c| c.nombre == n).unwrap();
    let (pmi, sem) = (busca("pmi-distintos"), busca("sem-datos"));
    let (_carpeta, ruta) = banco.montar_base("distintos");
    let datos = carpeta_datos(sem);
    let (codigo, out, _) = correr(
        &["--db".to_owned(), ruta.to_str().unwrap().to_owned()],
        sem,
        &datos,
    );
    assert_eq!(codigo, 0);
    igual(
        "ambos: stdout",
        &out,
        &format!("{}{}", pmi.stdout, sem.stdout),
    );
}

#[test]
fn grafo_rechaza_usos_incorrectos() {
    let banco = Banco::cargar();
    let caso = banco.casos("grafo").remove(0);
    let (_carpeta, ruta) = banco.montar_base("vacia");
    let datos = carpeta_datos(&caso);
    let db = ruta.to_str().unwrap().to_owned();
    for malos in [
        vec!["rara"],
        vec!["--rara"],
        vec!["pmi", "semantico"],
        vec!["semantico", "--umbral", "x"],
        vec!["semantico", "--umbral=NaN"],
        vec!["semantico", "--max-por-nodo", "0"],
        vec!["semantico", "--max-por-nodo", "-3"],
        vec!["--umbral"],
    ] {
        let mut a: Vec<String> = malos.iter().map(|s| (*s).to_owned()).collect();
        a.push("--db".to_owned());
        a.push(db.clone());
        let (codigo, _, err) = correr(&a, &caso, &datos);
        assert_eq!(codigo, 2, "{malos:?}: {err}");
    }
    // Base inexistente: 1 y nada creado.
    let (codigo, _, _) = correr(
        &[
            "pmi".to_owned(),
            "--db".to_owned(),
            "no/existe.db".to_owned(),
        ],
        &caso,
        &datos,
    );
    assert_eq!(codigo, 1);
    assert!(!Path::new("no/existe.db").exists());
    let _ = json::Valor::Nulo;
}
