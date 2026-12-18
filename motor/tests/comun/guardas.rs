//! Ayudas de las pruebas de las guardas de las capas (freno de escritura): una base con capas ya
//! creadas y las entradas REALES de Claude Code capturadas en la fase 0, con los campos que cada
//! caso necesita cambiados.

use engram_motor::almacen::capas::{crear_capa, CuandoDeCapa, NombreDeCapa, PatronesDeCapa};
use engram_motor::almacen::{Almacen, Opciones};
use engram_motor::json::{escribir, leer, Valor};
use std::path::Path;

/// Carpeta de las entradas reales, relativa a este crate (la misma para `motor/tests` y para
/// `engram/tests`, que monta este módulo con `#[path]`).
pub const REALES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../engram/tests/vectores/entradas_reales"
);

/// Crea (o abre) la base de `bd` y le da las capas `(nombre, patrones)`. Se cierra al volver: el
/// demonio de la prueba la abre después y las ve ya guardadas.
pub fn base_con_capas(bd: &Path, capas: &[(&str, &[&str])]) {
    let (mut a, _): (Almacen, _) = Almacen::abrir(Opciones::nuevas(bd)).unwrap();
    for (nombre, patrones) in capas {
        let n = NombreDeCapa::nuevo(nombre).unwrap();
        let c = CuandoDeCapa::nuevo("cuando toque").unwrap();
        let p = PatronesDeCapa::nuevos(patrones).unwrap();
        a.escribir(|t| crear_capa(t, &n, &c, &p)).unwrap();
    }
}

/// Entrada real `fichero` (sin `.json`) con los campos de primer nivel de `cambios` sustituidos,
/// como texto JSON tal cual lo recibiría el hook por la entrada estándar.
pub fn entrada_real(fichero: &str, cambios: &[(&str, &str)]) -> String {
    let texto = std::fs::read_to_string(format!("{REALES}/{fichero}.json")).unwrap();
    let mut v = leer(&texto).unwrap();
    let Valor::Objeto(o) = &mut v else {
        panic!("la entrada real no es un objeto");
    };
    for (clave, json) in cambios {
        o.insertar(*clave, leer(json).unwrap());
    }
    escribir(&v).unwrap()
}
