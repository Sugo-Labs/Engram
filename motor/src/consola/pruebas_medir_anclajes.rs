//! Prueba DIFERENCIAL de `engram medir-anclajes` contra `bin/measure-anchors.js` de Node (casos
//! `anclajes-*` de `tests/datos/gen_consola.mjs`): corpus vacío, de 1 y 2 memorias, mayor y menor
//! que la muestra, muestra igual al corpus, backend del `.env` y fallo del embebedor; informe por
//! stderr, código y fichero de anclajes escrito.
//!
//! El azar manda en parte del resultado (el ruido A1 son pares aleatorios y la muestra, si es
//! menor que el corpus, también), y es aleatorio hasta en Node (la media de A1 cambia entre
//! ejecuciones del MISMO script). Por eso la comparación es EXACTA donde el resultado es
//! determinista (corpus de 0, 1 o 2 memorias: no hay nada que sortear) y por PROPIEDAD en el resto:
//! mismos `backend`, `n`, `note` y orden de claves, A2 y A3 exactos si la muestra cubre el corpus
//! (el vecino más cercano y la lesson frente a su trigger no dependen del orden), y percentiles de
//! A1 acotados y monótonos.
//!
//! Divergencias declaradas (D-580, D-581): Rust mide además A1c/A2c (anclajes con consultas cortas:
//! dos líneas del informe y tres claves del fichero que Node no tiene) y se niega a guardar una
//! muestra menor de 30 memorias salvo `--forzar` (Node no tiene mínimo). Por eso la comparación
//! con Node pasa `--forzar` (sus corpus de 1 a 3 memorias son justo el caso que Rust rechaza), quita
//! de la salida de Rust lo que D-580 añade antes de cotejar el resto IGUAL que antes, y comprueba
//! aparte la forma de lo añadido y el rechazo.
//!
//! Cambia respecto a Node el argumento de la muestra (`--muestra N` en lugar del posicional) y
//! que una base inexistente sale con 3 en vez de crearse vacía; esos casos son propios de Rust.

use std::path::Path;

use super::medir_anclajes;
use crate::almacen::consola::banco::{con_raiz_de_prueba, igual, montar_raiz, Banco};
use crate::almacen::consola::marcadores::Marcadores;
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::json::{self, Valor};

/// Los argumentos de Rust de un caso de Node: el posicional de la muestra pasa a `--muestra`.
fn argumentos(ruta: &Path, args_de_node: &[String]) -> Vec<String> {
    let mut v = vec![
        "--forzar".to_owned(),
        "--db".to_owned(),
        ruta.to_str().unwrap().to_owned(),
    ];
    for a in args_de_node {
        v.push("--muestra".to_owned());
        v.push(a.clone());
    }
    v
}

/// Lo que añade D-580 al fichero de anclajes de Rust y Node no tiene.
const CLAVES_D580: [&str; 3] = [
    "A1c_ruido_corto",
    "A2c_relevante_corto",
    "separabilidad_corta",
];

/// Quita del informe de Rust las líneas de D-580 (los anclajes cortos).
fn sin_lineas_d580(informe: &str) -> String {
    informe
        .split_inclusive('\n')
        .filter(|l| {
            !(l.starts_with("[anchors] A1c")
                || l.starts_with("[anchors] A2c")
                || l.starts_with("[anchors] separabilidad corta"))
        })
        .collect()
}

/// El fichero de Rust sin las claves de D-580 y con la forma de Node, tras comprobar que las
/// trae y que sus resúmenes son coherentes (la forma de Rust de lo que Node no tiene).
pub(super) fn sin_claves_d580(escrito: &str) -> String {
    let mut v = leer_json(escrito);
    let Valor::Objeto(o) = &mut v else {
        panic!("el fichero no es un objeto");
    };
    for k in CLAVES_D580 {
        let quitada = o.eliminar(k);
        assert!(quitada.is_some(), "falta la clave de D-580 {k}");
        // Con 1 o 2 memorias no hay pares y el resumen es `null` en todo (como A1 y A3 de Node).
        let resumen = quitada.as_ref().unwrap();
        if k != "separabilidad_corta" && resumen.campo("p10").is_some_and(|p| !p.es_nulo()) {
            comprobar_resumen(k, resumen);
        }
    }
    json::escribir_sangrado(&v).unwrap()
}

/// Las líneas del informe que SÍ son comparables siempre: la cabecera, `n` y el destino.
fn lineas_fijas(informe: &str) -> Vec<&str> {
    informe
        .lines()
        .filter(|l| {
            l.starts_with("[anchors] backend=")
                || l.starts_with("[anchors] n=")
                || l.starts_with("[anchors] corpus vacío")
                || l.starts_with("[anchors] →")
        })
        .collect()
}

fn leer_json(texto: &str) -> Valor {
    json::leer(texto).expect("el fichero de anclajes es JSON")
}

/// Las claves de primer nivel, en su orden (el del fichero de Node).
fn claves(v: &Valor) -> Vec<String> {
    v.como_objeto()
        .expect("objeto")
        .iter()
        .map(|(k, _)| k.to_string())
        .collect()
}

/// Un resumen de percentiles: `mean` aparte y el resto monótono y dentro del rango del coseno.
fn comprobar_resumen(nombre: &str, resumen: &Valor) {
    let n = |k: &str| {
        resumen
            .campo(k)
            .and_then(Valor::como_numero)
            .unwrap_or_else(|| panic!("{nombre}: falta {k}"))
    };
    let p = [n("p10"), n("p50"), n("p90"), n("p95"), n("p99")];
    assert!(
        p.windows(2).all(|w| w[0] <= w[1]),
        "{nombre}: percentiles no monótonos {p:?}"
    );
    assert!(
        p.iter().all(|x| (-1.0001..=1.0001).contains(x)),
        "{nombre}: fuera del rango del coseno {p:?}"
    );
    assert!(
        (-1.0001..=1.0001).contains(&n("mean")),
        "{nombre}: media fuera del rango"
    );
}

#[test]
fn medir_anclajes_da_lo_mismo_que_measure_anchors_js() {
    let banco = Banco::cargar();
    let vacia = crate::config::Config::desde_pares::<[(&str, &str); 0], &str, &str>([]);
    for c in banco.casos("medir-anclajes") {
        let (_carpeta, ruta) = banco.montar_base(c.base.as_deref().unwrap());
        let raiz = montar_raiz(&c);
        let args = argumentos(&ruta, &c.args);
        let (codigo, out, err) = con_raiz_de_prueba(
            &vacia,
            raiz.ruta(),
            c.reloj,
            &EmbebedorSintetico,
            &EmbebedorSintetico,
            |e, o, er| medir_anclajes::ejecutar(&args, e, o, er),
        );
        assert_eq!(codigo, c.codigo, "{}: código; stderr: {err}", c.nombre);
        let fichero = raiz.fichero("data/anchors-qwen-gguf.json");
        let node = c.raiz_tras.iter().find_map(|(k, v)| {
            (k == "data/anchors-qwen-gguf.json")
                .then(|| v.clone())
                .flatten()
        });

        if c.codigo != 0 {
            // Node muere con traza; Rust informa del error y no deja fichero.
            assert!(err.contains("[anchors] error:"), "{}: {err}", c.nombre);
            assert!(
                !fichero.exists(),
                "{}: fichero escrito tras el fallo",
                c.nombre
            );
            continue;
        }
        assert_eq!(out, c.stdout, "{}: stdout", c.nombre);
        let informe = Marcadores::nuevos()
            .con_ruta("@@base", &ruta)
            .con_ruta("@@raiz", raiz.ruta())
            .marcar(&sin_lineas_d580(&err));
        let escrito = std::fs::read_to_string(&fichero).ok();
        assert_eq!(
            escrito.is_some(),
            node.is_some(),
            "{}: ¿fichero de anclajes?",
            c.nombre
        );
        let (Some(escrito), Some(node)) = (escrito, node) else {
            // Corpus vacío: nada escrito y el mismo informe.
            igual(&format!("{}: stderr", c.nombre), &informe, &c.stderr);
            continue;
        };

        let determinista = ["anclajes-una", "anclajes-dos"].contains(&c.nombre.as_str());
        if determinista {
            igual(&format!("{}: stderr", c.nombre), &informe, &c.stderr);
        } else {
            // Con azar: cabecera, n y destino idénticos; el fichero, por propiedades.
            igual(
                &format!("{}: líneas fijas", c.nombre),
                &lineas_fijas(&informe).join(
                    "
",
                ),
                &lineas_fijas(&c.stderr).join(
                    "
",
                ),
            );
        }
        comparar_fichero(
            &c.nombre,
            &escrito,
            &node,
            determinista,
            !c.nombre.contains("muestra-menor"),
        );
    }
}

/// Compara el fichero de anclajes de Rust con el de Node: EXACTO si el resultado es determinista;
/// si no, mismos `backend`, `n`, `note` y orden de claves, A2 y A3 exactos cuando la muestra cubre
/// el corpus (la muestra menor sortea también esos dos) y A1, A2 y A3 acotados y monótonos.
pub(super) fn comparar_fichero(
    nombre: &str,
    escrito: &str,
    node: &str,
    determinista: bool,
    cubre_el_corpus: bool,
) {
    // D-580: lo que Rust añade se comprueba y se quita antes de cotejar con Node, aquí y no en cada
    // llamador (esta función la usan también las pruebas de `cambiar-embebedor`).
    let escrito = &sin_claves_d580(escrito);
    if determinista {
        igual(&format!("{nombre}: fichero"), escrito, node);
        return;
    }
    let (r, n) = (leer_json(escrito), leer_json(node));
    assert_eq!(claves(&r), claves(&n), "{nombre}: claves del fichero");
    let mut iguales = vec!["backend", "n", "note"];
    if cubre_el_corpus {
        iguales.extend(["A2_relevante", "A3_relacionado"]);
    }
    for k in iguales {
        assert_eq!(
            json::escribir(r.campo(k).unwrap()).unwrap(),
            json::escribir(n.campo(k).unwrap()).unwrap(),
            "{nombre}: {k}"
        );
    }
    for k in ["A1_ruido", "A2_relevante", "A3_relacionado"] {
        comprobar_resumen(&format!("{nombre}: {k}"), r.campo(k).unwrap());
    }
}

#[test]
fn medir_anclajes_base_ausente_ayuda_y_argumentos_invalidos() {
    let vacia = crate::config::Config::desde_pares::<[(&str, &str); 0], &str, &str>([]);
    let raiz = crate::almacen::pruebas_comunes::Carpeta::nueva();
    std::fs::create_dir_all(raiz.fichero("data")).unwrap();
    let ejecutar = |args: &[&str]| {
        let a: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        con_raiz_de_prueba(
            &vacia,
            raiz.ruta(),
            0,
            &EmbebedorSintetico,
            &EmbebedorSintetico,
            |e, o, er| medir_anclajes::ejecutar(&a, e, o, er),
        )
    };
    let (c, out, _) = ejecutar(&["--ayuda"]);
    assert_eq!(c, 0);
    assert!(out.contains("engram medir-anclajes"), "{out}");
    let (c, out, err) = ejecutar(&["--nada"]);
    assert_eq!(c, 2);
    assert!(
        out.is_empty() && err.contains("--nada") && err.contains("--help"),
        "{out}{err}"
    );
    for malo in ["0", "-3", "abc", "1.5"] {
        let (c, _, err) = ejecutar(&["--muestra", malo]);
        assert_eq!(c, 2, "--muestra {malo}: {err}");
    }
    let inexistente = raiz.fichero("no-existe.db");
    let (c, _, _) = ejecutar(&["--db", inexistente.to_str().unwrap()]);
    assert_eq!(c, 3);
    assert!(!inexistente.exists(), "la orden no debe crear la base");
    assert!(
        !raiz.fichero("data/anchors-qwen-gguf.json").exists(),
        "sin base no hay anclajes"
    );
}

#[test]
fn medir_anclajes_no_pisa_un_calibrado_con_una_muestra_menor_del_minimo() {
    // D-581: sin `--forzar`, una muestra pedida o realmente medida menor de 30 no guarda nada.
    let banco = Banco::cargar();
    let vacia = crate::config::Config::desde_pares::<[(&str, &str); 0], &str, &str>([]);
    let caso = banco
        .casos("medir-anclajes")
        .into_iter()
        .find(|c| c.nombre == "anclajes-dos")
        .expect("el caso de dos memorias");
    let (_carpeta, ruta) = banco.montar_base(caso.base.as_deref().unwrap());
    let raiz = montar_raiz(&caso);
    let previo = "calibrado previo de 400";
    let fichero = raiz.fichero("data/anchors-qwen-gguf.json");
    std::fs::create_dir_all(fichero.parent().unwrap()).unwrap();
    std::fs::write(&fichero, previo).unwrap();
    let ejecutar = |extra: &[&str]| {
        let mut a = vec!["--db".to_owned(), ruta.to_str().unwrap().to_owned()];
        a.extend(extra.iter().map(|s| (*s).to_owned()));
        con_raiz_de_prueba(
            &vacia,
            raiz.ruta(),
            caso.reloj,
            &EmbebedorSintetico,
            &EmbebedorSintetico,
            |e, o, er| medir_anclajes::ejecutar(&a, e, o, er),
        )
    };
    // Muestra pedida pequeña: error de uso antes de embeber nada.
    let (c, _, err) = ejecutar(&["--muestra", "3"]);
    assert_eq!(c, 2, "{err}");
    assert!(err.contains("--forzar") && err.contains("30"), "{err}");
    // Muestra pedida grande pero corpus de dos: se mide y se rechaza el guardado.
    let (c, _, err) = ejecutar(&[]);
    assert_eq!(c, 1, "{err}");
    assert!(err.contains("2 memorias") && err.contains("30"), "{err}");
    assert_eq!(std::fs::read_to_string(&fichero).unwrap(), previo);
    // Con `--forzar` se guarda, y trae los cortos.
    let (c, _, err) = ejecutar(&["--forzar"]);
    assert_eq!(c, 0, "{err}");
    let nuevo = std::fs::read_to_string(&fichero).unwrap();
    assert_ne!(nuevo, previo);
    assert!(nuevo.contains("A1c_ruido_corto") && nuevo.contains("A2c_relevante_corto"));
}
