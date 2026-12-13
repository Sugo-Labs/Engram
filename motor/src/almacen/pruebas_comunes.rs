//! Piezas comunes de las pruebas del almacén (envoltorio de SQLite y esquema): una carpeta
//! temporal propia por prueba, para que ninguna toque nada fuera de ella ni dependa de otra, y
//! lo necesario para reconstruir una base desde los volcados que generan `gen_esquema.mjs` y
//! `gen_vec0.mjs` (referencias de Node en `tests/datos/`). Solo se compila con `cargo test`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(crate) use super::volcado::{
    abrir, bytes_de, bytes_de_semilla, construir_desde_volcado, construir_en, vector_de_semilla,
};
use crate::almacen::sqlite::Conexion;
use crate::json::{self, Valor as Json};

static CONTADOR: AtomicUsize = AtomicUsize::new(0);

/// Carpeta temporal propia de una prueba; se borra al soltarla (también si la prueba falla).
pub(crate) struct Carpeta(PathBuf);

impl Carpeta {
    /// Carpeta nueva y vacía bajo la temporal del sistema (única por proceso y por llamada).
    pub(crate) fn nueva() -> Carpeta {
        let n = CONTADOR.fetch_add(1, Ordering::Relaxed);
        let d =
            std::env::temp_dir().join(format!("engram-motor-almacen-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Carpeta(d)
    }

    /// Ruta de la propia carpeta (la raíz de una instalación de prueba, por ejemplo).
    pub(crate) fn ruta(&self) -> &Path {
        &self.0
    }

    /// Ruta de un fichero dentro de la carpeta.
    pub(crate) fn fichero(&self, nombre: impl AsRef<std::path::Path>) -> PathBuf {
        self.0.join(nombre)
    }
}

impl Drop for Carpeta {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Lee una referencia JSON de `tests/datos/` (la regenera su generador de Node).
pub(crate) fn leer_referencia(nombre: &str) -> Json {
    let ruta = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/datos")
        .join(nombre);
    let texto = std::fs::read_to_string(&ruta).unwrap_or_else(|e| {
        panic!(
            "falta {} (regenerar con su generador .mjs): {e}",
            ruta.display()
        )
    });
    json::leer(&texto).unwrap()
}

/// Un caso del volcado de `vec0_node.json` por su nombre.
pub(crate) fn caso<'a>(r: &'a Json, nombre: &str) -> &'a Json {
    r.campo("casos")
        .unwrap()
        .como_lista()
        .unwrap()
        .iter()
        .find(|c| c.campo("nombre").unwrap().como_texto() == Some(nombre))
        .unwrap_or_else(|| panic!("no hay el caso «{nombre}»"))
}

/// Reconstruye la base de un caso en `dir/t.db`, con sus `vec0` declaradas y su `user_version`, y
/// devuelve una conexión ABIERTA DE NUEVO (la declaración de las `vec0` se lee del disco).
pub(crate) fn construir(dir: &Carpeta, caso: &Json) -> Conexion {
    let ruta = dir.fichero("t.db");
    construir_en(&ruta, caso.campo("volcado").unwrap());
    abrir(&ruta)
}
