//! Lo que se cuenta de la Colmena es lo que hace: los Sparks nacen compartidos si estás en una, los
//! puede leer cualquiera de tu empresa salvo los bloqueos entre grupos que aplica el servidor, y
//! ocultar no borra copias. Un texto que prometa más privacidad de la que hay es un fallo.
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]

use engram_motor::json::{leer, Valor};
use std::path::{Path, PathBuf};

/// Lo que ningún texto puede volver a decir (en minúsculas y con los espacios colapsados).
const FALSEDADES: &[&str] = &[
    "que marcas como compartibles",
    "que marques como compartibles",
    "marcados compartibles",
    "sparks como compartibles",
    "nacen privados",
    "privados por defecto",
    "privado por defecto",
    "solo tu grupo",
    "solo los de tu grupo",
    "tu círculo",
    "con el círculo",
];

fn raiz() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn recoger(carpeta: &Path, extensiones: &[&str], fuera: &mut Vec<PathBuf>) {
    for e in std::fs::read_dir(carpeta).unwrap() {
        let ruta = e.unwrap().path();
        if ruta.is_dir() {
            recoger(&ruta, extensiones, fuera);
        } else if ruta
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| extensiones.contains(&x))
        {
            fuera.push(ruta);
        }
    }
}

fn falsedades_en(texto: &str) -> Vec<&'static str> {
    let llano = texto
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    FALSEDADES
        .iter()
        .copied()
        .filter(|f| llano.contains(f))
        .collect()
}

#[test]
fn ningun_texto_promete_una_privacidad_que_no_hay() {
    let raiz = raiz();
    let mut ficheros = vec![raiz.join("README.md")];
    recoger(&raiz.join("docs"), &["md"], &mut ficheros);
    recoger(&raiz.join("recursos"), &["json", "md"], &mut ficheros);
    recoger(&raiz.join("web"), &["js", "html"], &mut ficheros);
    for fuente in ["motor/src", "engram/src"] {
        recoger(&raiz.join(fuente), &["rs"], &mut ficheros);
    }
    // Ahí se citan a propósito los textos que tenía Node, para compararlos.
    let citas = Path::new("herramientas").join("diferencial");
    ficheros.retain(|f| !f.parent().is_some_and(|p| p.ends_with(&citas)));
    assert!(ficheros.len() > 100, "se han mirado {}", ficheros.len());
    let malos: Vec<String> = ficheros
        .iter()
        .flat_map(|f| {
            falsedades_en(&std::fs::read_to_string(f).unwrap())
                .into_iter()
                .map(|x| format!("{}: «{x}»", f.display()))
        })
        .collect();
    assert!(malos.is_empty(), "{malos:#?}");
}

#[test]
fn el_readme_y_el_ajuste_dicen_quien_lee_y_como_ocultar() {
    let raiz = raiz();
    let readme = std::fs::read_to_string(raiz.join("README.md")).unwrap();
    let parrafo = readme
        .lines()
        .find(|l| l.contains("**Colmena federada"))
        .unwrap();
    let catalogo = std::fs::read_to_string(raiz.join("recursos/env-catalog.json")).unwrap();
    assert!(catalogo.contains("\"ENGRAM_HIVE\""));
    let ajuste = entrada(&leer(&catalogo).unwrap(), "ENGRAM_HIVE")
        .unwrap_or_else(|| panic!("el catálogo no tiene ENGRAM_HIVE"));
    for texto in [parrafo, ajuste.as_str()] {
        for verdad in [
            "nacen compartidos",
            "cualquiera de tu empresa",
            "bloqueos entre grupos",
            "engram colmena ocultar",
            "no borra las copias",
        ] {
            assert!(texto.contains(verdad), "falta «{verdad}» en: {texto}");
        }
    }
}

/// Descripción del ajuste `clave`, esté donde esté en el catálogo.
fn entrada(v: &Valor, clave: &str) -> Option<String> {
    if v.campo("key").and_then(Valor::como_texto) == Some(clave) {
        return v
            .campo("descripcion")
            .and_then(Valor::como_texto)
            .map(str::to_owned);
    }
    match v {
        Valor::Lista(l) => l.iter().find_map(|x| entrada(x, clave)),
        Valor::Objeto(o) => o.iter().find_map(|(_, x)| entrada(x, clave)),
        _ => None,
    }
}
