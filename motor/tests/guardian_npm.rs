//! Cerrojo del `package.json` guardián de la raíz (D-725): sustituye al viejo
//! `tests/cargo-version.test.js`, que ataba la versión de Node a la de Cargo.
//!
//! El guardián existe para quien, desde una 4.x, lance su `npm run upgrade` de siempre: salta al
//! último tag y ejecuta `npm install`, cuyo `preinstall` (`guardian.cjs`) escribe el camino correcto
//! y sale con error, de modo que el upgrade viejo vuelve atrás solo. Tres reglas que el fichero de
//! npm no puede comprobar por sí mismo:
//!
//! - el texto que enseña (cuyo dueño es `guardian.cjs`) dice lo esencial y no manda a ninguna
//!   versión intermedia de Node;
//! - su `version` es la del ejecutable (`Cargo.toml`, única fuente desde D-723);
//! - su `name` es el que reconoce `rutas::es_raiz` como clon de desarrollo (D-68).
//!
//! Y que sea mínimo: sin dependencias ni más guion que el `preinstall`, para que `npm install` no
//! descargue nada antes de fallar.
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

use engram_motor::actualizador::version::Version;
use engram_motor::json::{leer, Valor};
use engram_motor::rutas::{Rutas, NOMBRE_PAQUETE};
use std::path::PathBuf;

/// Raíz del repositorio (donde viven `package.json` y `guardian.cjs`).
fn raiz() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn paquete() -> Valor {
    leer(&std::fs::read_to_string(raiz().join("package.json")).unwrap()).unwrap()
}

fn texto<'a>(v: &'a Valor, clave: &str) -> Option<&'a str> {
    v.campo(clave).and_then(Valor::como_texto)
}

/// (a) El guion del `preinstall` es el guardián y es lo único que hace, y su texto dice lo esencial.
#[test]
fn el_preinstall_es_el_guardian_y_su_texto_dice_lo_esencial() {
    let p = paquete();
    let guiones = p.campo("scripts").and_then(Valor::como_objeto).unwrap();
    let nombres: Vec<&str> = guiones.iter().map(|(k, _)| k).collect();
    assert_eq!(
        nombres,
        ["preinstall"],
        "el guardián solo lleva el preinstall"
    );
    let preinstall = guiones
        .iter()
        .find(|(k, _)| *k == "preinstall")
        .and_then(|(_, v)| v.como_texto())
        .unwrap();
    assert_eq!(preinstall, "node guardian.cjs");
    // El fichero lleva el texto en una sola línea `var TEXTO = '...';`; con fin de línea del
    // `autocrlf` de la máquina, así que se compara la línea sin su `\r`.
    let guion = std::fs::read_to_string(raiz().join("guardian.cjs")).unwrap();
    let linea = guion
        .lines()
        .find_map(|l| l.trim_end_matches('\r').strip_prefix("var TEXTO = '"))
        .and_then(|resto| resto.strip_suffix("';"))
        .expect("guardian.cjs declara `var TEXTO = '...';`");
    // Lo que la persona necesita leer: Node ya no es el camino, su 4.x sigue como estaba y dónde
    // bajar el instalador. Y nada de pasos intermedios por una versión de Node.
    for esencial in [
        "ya no usa Node",
        "sigue funcionando tal cual",
        "https://github.com/Sugo-Labs/Engram/releases",
        "trasladar tus memorias",
        "cierra todos los clientes que usan Engram",
    ] {
        assert!(linea.contains(esencial), "falta «{esencial}» en: {linea}");
    }
    assert!(
        !linea.contains("4.23") && !linea.contains("npm run upgrade"),
        "no manda a ninguna versión intermedia: {linea}"
    );
    assert!(
        !linea.contains('\'') && !linea.contains('\\'),
        "el texto no puede romper la cadena de JavaScript entre comillas simples"
    );
}

/// (b) La versión del guardián es la del ejecutable (la de `Cargo.toml`).
#[test]
fn la_version_del_guardian_es_la_de_cargo() {
    assert_eq!(
        texto(&paquete(), "version"),
        Some(Version::texto_del_ejecutable())
    );
}

/// (c) El nombre es el que marca el clon de desarrollo, y la raíz del repositorio se reconoce.
#[test]
fn el_nombre_marca_el_clon_de_desarrollo() {
    assert_eq!(texto(&paquete(), "name"), Some(NOMBRE_PAQUETE));
    assert!(Rutas::desde_raiz(raiz()).es_repositorio());
}

/// Mínimo: privado y sin nada que instalar.
#[test]
fn el_guardian_no_instala_nada() {
    let p = paquete();
    assert_eq!(
        p.campo("private").and_then(Valor::como_booleano),
        Some(true)
    );
    for clave in [
        "dependencies",
        "devDependencies",
        "optionalDependencies",
        "peerDependencies",
        "bundleDependencies",
        "bin",
        "workspaces",
    ] {
        assert!(p.campo(clave).is_none(), "el guardián no lleva `{clave}`");
    }
}
