#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
//! Vigila la SQLite ADOPTADA: que lo que hay en `motor/adoptadas/sqlite/` es lo que dice
//! `PROCEDENCIA.txt`.
//!
//! Por qué existe: es C ajeno compilado por nosotros. Sin esta prueba, una edición accidental
//! del `.c` o un cambio de finales de línea por git (`-text` en `.gitattributes` lo evita)
//! pasarían inadvertidos. La versión, el modo de hilos y las opciones de la SQLite enlazada las
//! comprueban las pruebas del envoltorio (`motor/src/almacen/sqlite/pruebas.rs`).

// Las funciones auxiliares (no marcadas `#[test]`) también pueden hacer unwrap: aquí un pánico
// ES el fallo de la prueba.
#![expect(
    clippy::unwrap_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]

use engram_motor::cifra::{hex_codificar, sha256};
use std::path::PathBuf;

fn carpeta() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("adoptadas")
        .join("sqlite")
}

/// Valor de una línea `clave: valor` de `PROCEDENCIA.txt` (su formato es el contrato).
fn procedencia(clave: &str) -> String {
    let texto = std::fs::read_to_string(carpeta().join("PROCEDENCIA.txt")).unwrap();
    let prefijo = format!("{clave}: ");
    texto
        .lines()
        .find_map(|l| l.strip_prefix(prefijo.as_str()))
        .unwrap_or_else(|| panic!("PROCEDENCIA.txt no tiene la línea «{clave}»"))
        .to_string()
}

#[test]
fn las_huellas_de_los_ficheros_adoptados_coinciden_con_procedencia() {
    for fichero in ["sqlite3.c", "sqlite3.h"] {
        let bytes = std::fs::read(carpeta().join(fichero)).unwrap();
        let esperada = procedencia(&format!("sha256_{fichero}"));
        assert_eq!(
            hex_codificar(&sha256(&bytes)),
            esperada,
            "{fichero} difiere de PROCEDENCIA.txt: una edición accidental o un cambio de finales de línea (¿falta `-text` en .gitattributes?)"
        );
    }
}
