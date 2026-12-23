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

/// Tope en bytes de la ruta de un socket Unix que las pruebas aceptan (límite real 104, con margen).
const TOPE_RUTA_SOCKET: usize = 100;

/// Lo que añade el producto a la carpeta de la base para dejar el socket del demonio.
const COLA_RUTA_SOCKET: &str = "/run/sugo-engram-0123456789ab.sock";

/// Carpeta temporal propia de una prueba; se borra al soltarla (también si la prueba falla).
pub(crate) struct Carpeta(PathBuf);

impl Carpeta {
    /// Carpeta nueva y vacía bajo la temporal del sistema (única por proceso y por llamada).
    pub(crate) fn nueva() -> Carpeta {
        let n = CONTADOR.fetch_add(1, Ordering::Relaxed);
        let d =
            std::env::temp_dir().join(format!("engram-motor-almacen-{}-{n}", std::process::id()));
        Carpeta::vacia(d)
    }

    /// Crea `d` vacía y, en Unix, solo del usuario: una base en una carpeta abierta se avisa.
    fn vacia(d: PathBuf) -> Carpeta {
        let _ = std::fs::remove_dir_all(&d);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&d)
                .unwrap();
        }
        #[cfg(not(unix))]
        std::fs::create_dir_all(&d).unwrap();
        Carpeta(d)
    }

    /// Carpeta nueva con ruta CORTA para pruebas que levantan un demonio real: su socket Unix
    /// cuelga de ella y `sun_path` admite 104 bytes en macOS (108 en Linux), mientras que el
    /// `TMPDIR` de macOS (`/var/folders/xx/…/T/`) ya ocupa ~50. En Unix cuelga de `/tmp` con el
    /// nombre recortado, privada (0700); en Windows no hay ese límite y se usa la temporal del
    /// sistema. Misma idea que `dir_temporal` de `motor/tests/comun/mod.rs` (ese vive en otro
    /// crate de pruebas y no es alcanzable desde `src`; si cambia la regla, cambia en los dos).
    ///
    /// Se prueba con [`Carpeta::ruta_socket_cabe`] por quien levanta el demonio.
    pub(crate) fn corta(nombre: &str) -> Carpeta {
        let n = CONTADOR.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let d = if cfg!(unix) && Path::new("/tmp").is_dir() {
            let corto: String = nombre.chars().take(16).collect();
            PathBuf::from("/tmp").join(format!("em-{corto}-{pid}-{n}"))
        } else {
            std::env::temp_dir().join(format!("engram-motor-{nombre}-{pid}-{n}"))
        };
        Carpeta::vacia(d)
    }

    /// Falla con la ruta y su longitud si el socket de un demonio cuya base está en esta carpeta
    /// no cabe en [`TOPE_RUTA_SOCKET`] bytes (solo Unix): se ve en cualquier
    /// sistema y no solo en macOS, con un mensaje que dice qué ruta era.
    pub(crate) fn ruta_socket_cabe(&self) {
        if cfg!(unix) {
            let previsible = self.0.to_string_lossy().len() + COLA_RUTA_SOCKET.len();
            assert!(
                previsible <= TOPE_RUTA_SOCKET,
                "la ruta del socket de {} medirá {previsible} bytes y el tope es {TOPE_RUTA_SOCKET} \
                 (sun_path: 104 en macOS, 108 en Linux): acorta el nombre de la prueba",
                self.0.display()
            );
        }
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
    /// Dejar restos es un fallo de la prueba: casi siempre, una base que sigue abierta porque su
    /// dueño declara la carpeta antes que ella y Rust suelta los campos en ese orden.
    fn drop(&mut self) {
        let borrada = crate::reintento::con_reintento(|| match std::fs::remove_dir_all(&self.0) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            r => r,
        });
        if !std::thread::panicking() {
            borrada.unwrap_or_else(|e| panic!("no se pudo borrar {}: {e}", self.0.display()));
        }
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

/// xorshift64 con semilla fija: las secuencias al azar de las pruebas del almacén son
/// reproducibles. Una sola para todas (vectores, conjunto de preferencias); cada prueba le añade
/// en su módulo lo que saca de ella.
pub(crate) struct Azar(pub(crate) u64);

impl Azar {
    /// Siguiente número de la secuencia.
    pub(crate) fn siguiente(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// Un número en `0..n` (`n > 0`).
    pub(crate) fn hasta(&mut self, n: usize) -> usize {
        (self.siguiente() % n as u64) as usize
    }
}

/// Almacén vacío en modo demonio con el reloj congelado, dentro de `carpeta`. Lo comparten las
/// pruebas de los dominios que se montan SOBRE el almacén (mapa y métodos del demonio) y no
/// necesitan el arnés diferencial: así no hay una copia de la apertura en cada módulo.
pub(crate) fn almacen_vacio(carpeta: &Carpeta) -> crate::almacen::Almacen {
    use crate::almacen::{Almacen, ModoAlmacen, Opciones, Sincronizacion, PERFIL_POR_DEFECTO};
    Almacen::abrir(Opciones {
        ruta: carpeta.fichero("prueba.db"),
        perfil: PERFIL_POR_DEFECTO,
        estricto: false,
        sincronizacion: Sincronizacion::Normal,
        modo: ModoAlmacen::Demonio,
        reloj: || 1_780_000_000_000,
    })
    .unwrap()
    .0
}
