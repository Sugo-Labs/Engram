//! Prueba DIFERENCIAL de `engram buscar` contra `bin/search.js` de Node (casos de
//! `tests/datos/gen_consola.mjs`): texto, JSON, filtros, umbral, tope, corpus vacío, argumentos
//! inválidos; salida, código y estado de las tablas después (la búsqueda cuenta como exposición).
//!
//! Cambia el nombre de la orden y de dos opciones (`--top-k` -> `--max`, `--threshold` ->
//! `--umbral`, `--help` -> `--ayuda`); la prueba los traduce en los argumentos y en el texto de
//! Node. La ayuda y el error de análisis se comparan por código y contenido mínimo (el texto de
//! la ayuda es de cada orden). El embebedor es el sintético, gemelo del de Node, con la marca
//! `SEMILLA:<n>` para apuntar a los vectores de la base.

use std::path::Path;

use super::buscar;
use crate::almacen::consola::banco::{con_raiz_de_prueba, correr, estado_de, igual, Banco};
use crate::almacen::diferencial::estado::{diferencias, Estado};
use crate::herramientas::diferencial::dobles::EmbebedorSintetico;
use crate::herramientas::SinEmbebedor;
use crate::instalador::orden_en_path::orden_del_proceso;
use crate::recall::FuenteDeConsulta;

fn traducir(a: &str) -> String {
    match a {
        "--top-k" => "--max",
        "--threshold" => "--umbral",
        "--help" => "--ayuda",
        otro if otro.starts_with("--top-k=") => return otro.replacen("--top-k", "--max", 1),
        otro if otro.starts_with("--threshold=") => {
            return otro.replacen("--threshold", "--umbral", 1)
        }
        otro => otro,
    }
    .to_owned()
}

/// El texto de Node con los nombres de Rust.
fn a_nombres_de_rust(t: &str) -> String {
    t.replace("--threshold", "--umbral")
        .replace("--top-k", "--max")
        .replace("npm run migrate", "engram almacen migrar")
}

fn con_db(ruta: &Path, args: &[String]) -> Vec<String> {
    let mut v = vec!["--db".to_owned(), ruta.to_str().unwrap().to_owned()];
    v.extend(args.iter().map(|a| traducir(a)));
    v
}

#[test]
fn buscar_da_lo_mismo_que_search_js() {
    let banco = Banco::cargar();
    for c in banco.casos("buscar") {
        let (_carpeta, ruta) = banco.montar_base(c.base.as_deref().unwrap());
        let (codigo, out, err) = correr(
            buscar::ejecutar,
            &con_db(&ruta, &c.args),
            c.reloj,
            &EmbebedorSintetico,
            &EmbebedorSintetico,
        );
        // La consulta que falta es error de uso (2), no 1 como en Node.
        let esperado = if c.nombre.contains("sin-argumentos") {
            2
        } else {
            c.codigo
        };
        assert_eq!(codigo, esperado, "{}: código; stderr: {err}", c.nombre);
        // La ayuda y el error de análisis son texto de `crate::argumentos`, no el de Node: ayuda
        // pedida = stdout; uso erróneo = stderr con la línea que remite a la ayuda y stdout vacío.
        let solo_forma = c.nombre.contains("ayuda")
            || c.nombre.contains("sin-argumentos")
            || c.nombre.contains("desconocida")
            || c.nombre.ends_with("-sin-valor")
            || c.nombre == "buscar-max-negativo";
        if solo_forma {
            if codigo == 0 {
                assert!(
                    out.contains("engram buscar") && out.contains("--umbral") && err.is_empty(),
                    "{}: sin ayuda: {out}",
                    c.nombre
                );
            } else {
                assert!(out.is_empty(), "{}: stdout: {out}", c.nombre);
                assert!(
                    err.contains("engram buscar --help"),
                    "{}: sin la línea de ayuda: {err}",
                    c.nombre
                );
            }
        } else {
            igual(
                &format!("{}: stdout", c.nombre),
                &out,
                &a_nombres_de_rust(&c.stdout),
            );
            if c.codigo != 0 {
                igual(
                    &format!("{}: stderr", c.nombre),
                    &err,
                    &a_nombres_de_rust(&c.stderr),
                );
            }
        }
        let node = Estado::de_json(c.estado.as_ref().unwrap()).unwrap();
        let d = diferencias(&node, &estado_de(&ruta));
        assert!(d.is_empty(), "{}: estado distinto: {d:?}", c.nombre);
    }
}

/// Con el corpus vacío, la orden que se pide teclear viene de su dueño.
#[test]
fn buscar_sin_memorias_dicta_la_orden_tal_como_se_teclea_en_este_equipo() {
    let banco = Banco::cargar();
    let (carpeta, ruta) = banco.montar_base("vacia");
    let (_, out, err) = con_raiz_de_prueba(
        &crate::config::Config::default(),
        carpeta.ruta(),
        1_780_003_600_000,
        &SinEmbebedor,
        &SinEmbebedor,
        |entorno, out, err| {
            buscar::ejecutar(&con_db(&ruta, &["algo".to_owned()]), entorno, out, err)
        },
    );
    let migrar = orden_del_proceso(carpeta.ruta(), "almacen migrar");
    assert!(out.contains(&format!("Usa {migrar} para")), "{out}{err}");
}

#[test]
fn buscar_sin_base_sale_con_3_y_no_la_crea() {
    let (codigo, _, err) = correr(
        buscar::ejecutar,
        &["--db".to_owned(), "no/existe.db".to_owned(), "x".to_owned()],
        0,
        &SinEmbebedor,
        &SinEmbebedor,
    );
    assert_eq!(codigo, 3, "{err}");
    assert!(!Path::new("no/existe.db").exists());
}

/// Un embebedor que falla: la búsqueda lo cuenta como fallo (1) y, con `--json`, lo dice por stdout.
#[test]
fn buscar_con_el_embebedor_roto_falla_con_1_y_no_cuenta_exposicion() {
    struct Roto;
    impl FuenteDeConsulta for Roto {
        fn vector_de_consulta(&self, _: &str) -> Result<Vec<f32>, crate::error::ErrorEmbeddings> {
            Err(crate::error::ErrorEmbeddings::Modelo(
                crate::error::ErrorModelo::OpcionInvalida {
                    detalle: "roto".to_owned(),
                },
            ))
        }
    }
    let banco = Banco::cargar();
    let (_c, ruta) = banco.montar_base("datos");
    let antes = estado_de(&ruta);
    let (codigo, out, err) = correr(
        buscar::ejecutar,
        &con_db(&ruta, &["consulta".to_owned(), "--json".to_owned()]),
        1_780_003_600_000,
        &SinEmbebedor,
        &Roto,
    );
    assert_eq!(codigo, 1, "{err}");
    assert!(out.starts_with("{\"error\":"), "{out}");
    assert!(diferencias(&antes, &estado_de(&ruta)).is_empty());
}
