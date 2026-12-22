#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
//! Andamiaje común de las pruebas de `motor/tests` y de `engram/tests` (que lo montan con `#[path]`).
//!
//! Ninguna lanza `node` (D-369: en la 5.0 Node sale del repositorio): las diferenciales leen
//! oráculos CONGELADOS (`congelado.rs`: la respuesta que Node dio, grabada en `tests/datos/*_node.json`)
//! y los procesos auxiliares que eran de Node se sustituyeron por Rust (el demonio falso de
//! `falso.rs`, el demonio real `engram demonio` y el bróker de prueba de la Colmena, que vive en
//! `colmena_e2e/broker` y corre dentro del proceso de pruebas).
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
#![expect(
    dead_code,
    reason = "andamiaje de pruebas: cada prueba usa solo parte de sus ayudantes"
)]

pub mod armado;
pub mod broker_node;
pub mod cajon;
pub mod canal_local;
pub mod colmena;
pub mod congelado;
pub mod cruda;
pub mod demonio;
pub mod entorno;
pub mod falso;
pub mod guardas;
pub mod herramientas;
pub mod nodo;
pub mod proceso;
pub mod recall;
pub mod rest;
pub mod serie;
pub mod sin_modelos;
pub mod version;

use engram_motor::json::{escribir, Valor};
use engram_motor::rutas::Rutas;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

/// Evita que pruebas en paralelo (mismo pid) compartan carpeta.
static CONTADOR: AtomicUsize = AtomicUsize::new(0);

/// Exclusión mutua de los casos de UN binario de pruebas que comparten un recurso global (el
/// demonio real de la máquina, un puerto, la raíz del repositorio). Cada binario de `tests/` es un
/// proceso aparte con su propia copia de esta estática, así que serializa solo dentro del suyo.
static EXCLUSION: Mutex<()> = Mutex::new(());

/// Toma la exclusión de [`EXCLUSION`]. Un caso que falló envenena el cerrojo; aquí se ignora el
/// envenenado porque lo protegido no es un dato: sin esto un fallo arrastraría a todos los demás.
pub fn serie() -> MutexGuard<'static, ()> {
    EXCLUSION.lock().unwrap_or_else(|e| e.into_inner())
}

/// Generador pseudoaleatorio propio (SplitMix64) con semilla fija: los casos son
/// reproducibles al bit entre ejecuciones y máquinas, y no hace falta ninguna crate.
pub struct Azar(u64);

impl Azar {
    pub fn new(semilla: u64) -> Self {
        Azar(semilla)
    }

    pub fn siguiente(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Entero en `0..n` (n > 0).
    pub fn hasta(&mut self, n: usize) -> usize {
        (self.siguiente() % n as u64) as usize
    }

    /// Cierto con probabilidad `porcentaje`/100.
    pub fn chance(&mut self, porcentaje: usize) -> bool {
        self.hasta(100) < porcentaje
    }

    pub fn elegir<'a, T>(&mut self, opciones: &'a [T]) -> &'a T {
        &opciones[self.hasta(opciones.len())]
    }

    pub fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.siguiente() as u8).collect()
    }
}

/// Literal JSON de un texto (escapes de `JSON.stringify`), para armar a mano guiones y entradas.
/// Dueño único: `format!("{x:?}")` NO sirve (los escapes unicode de `Debug` no son JSON válido).
pub fn literal_json(texto: &str) -> String {
    escribir(&Valor::Texto(texto.to_string())).unwrap()
}

/// Carpeta que se borra al soltarse, también si la prueba falla. Se declara ANTES que lo que abra
/// ficheros dentro para soltarse DESPUÉS: en Windows un fichero abierto no se borra.
pub struct Limpieza(pub PathBuf);

impl Drop for Limpieza {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Carpeta que se borra al soltarse SOLO si la prueba pasa; si falla (pánico en curso) se
/// conserva para poder inspeccionarla. Es la regla de los bancos de paridad (borrar al acabar
/// bien, dejar el rastro al fallar) con un único dueño para los que reparten la carpeta entre
/// varios valores. Mismo orden de declaración que [`Limpieza`].
pub struct LimpiezaAlPasar(pub PathBuf);

impl Drop for LimpiezaAlPasar {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// Tope en bytes de la ruta de un socket Unix que las pruebas aceptan: el límite real es 104 en
/// macOS y 108 en Linux (`sun_path`, con su terminador); se deja un margen para no rozarlo.
const TOPE_RUTA_SOCKET: usize = 100;

/// Lo que añade el producto al `TMPDIR` de un montaje para dejar el socket del demonio:
/// `/tmp/sugo-engram/sugo-engram-<12 hex>.sock` (el `tmp` es el de [`Cajon`](cajon::Cajon) y de los
/// montajes, que apuntan `TMPDIR` a `<carpeta>/tmp`).
const COLA_RUTA_SOCKET: &str = "/tmp/sugo-engram/sugo-engram-0123456789ab.sock";

/// Carpeta temporal propia de una prueba (se crea limpia). Dueño ÚNICO de dónde viven las
/// carpetas de las pruebas con demonio.
///
/// Causa raíz del fallo en macOS: el demonio deja su socket Unix DENTRO de la carpeta de la prueba
/// y `sun_path` admite 104 bytes. El `TMPDIR` de macOS (`/var/folders/xx/…/T/`, ~50 bytes) más el
/// nombre largo y la cola del socket los superaba, y ~125 pruebas morían con «path must be shorter
/// than SUN_LEN». Por eso en Unix la carpeta cuelga de `/tmp` (ruta corta, la misma idea que ya
/// aplica `extension/core/test/arnes.mjs`) con el nombre recortado, privada (0700: lleva testigos y
/// bases) y NUNCA del `TMPDIR` heredado. En Windows no hay límite de este tipo y se usa el
/// temporal del sistema.
///
/// # Panics
/// Si no puede crear la carpeta o si, en Unix, el socket previsible no cabe en
/// [`TOPE_RUTA_SOCKET`] bytes: se falla aquí, con el motivo, y no horas después con un error del
/// sistema que no dice qué ruta era.
pub fn dir_temporal(nombre: &str) -> PathBuf {
    let n = CONTADOR.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let d = if cfg!(unix) && std::path::Path::new("/tmp").is_dir() {
        let corto: String = nombre.chars().take(16).collect();
        PathBuf::from("/tmp").join(format!("em-{corto}-{pid}-{n}"))
    } else {
        std::env::temp_dir().join(format!("engram-motor-{nombre}-{pid}-{n}"))
    };
    let _ = std::fs::remove_dir_all(&d);
    crear_privada(&d);
    if cfg!(unix) {
        let previsible = d.to_string_lossy().len() + COLA_RUTA_SOCKET.len();
        assert!(
            previsible <= TOPE_RUTA_SOCKET,
            "la ruta del socket de {} medirá {previsible} bytes y el tope es {TOPE_RUTA_SOCKET} \
             (sun_path: 104 en macOS, 108 en Linux): acorta el nombre de la prueba",
            d.display()
        );
    }
    d
}

/// Crea `d` (y sus padres) con modo 0700 en Unix.
fn crear_privada(d: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(d)
            .unwrap();
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(d).unwrap();
}

/// Raíz del repo de Engram (donde vive `src/` de Node), por el mismo camino que usará el motor.
pub fn raiz_repo() -> PathBuf {
    Rutas::detectar().unwrap().raiz().to_path_buf()
}

/// Ruta y valores de la primera diferencia entre dos documentos JSON (`None` si son iguales).
///
/// Por qué existe: con documentos grandes (el catálogo entero proyectado) el volcado de
/// `assert_eq!` ocupa cientos de KB y esconde dónde está la diferencia.
pub fn primera_diferencia(a: &Valor, b: &Valor) -> Option<String> {
    fn ir(a: &Valor, b: &Valor, ruta: &str) -> Option<String> {
        match (a, b) {
            (Valor::Lista(x), Valor::Lista(y)) => {
                for (i, (p, q)) in x.iter().zip(y.iter()).enumerate() {
                    if let Some(d) = ir(p, q, &format!("{ruta}[{i}]")) {
                        return Some(d);
                    }
                }
                (x.len() != y.len())
                    .then(|| format!("{ruta}: longitudes {} y {}", x.len(), y.len()))
            }
            (Valor::Objeto(x), Valor::Objeto(y)) => {
                for (k, p) in x.iter() {
                    match y.obtener(k) {
                        Some(q) => {
                            if let Some(d) = ir(p, q, &format!("{ruta}.{k}")) {
                                return Some(d);
                            }
                        }
                        None => return Some(format!("{ruta}.{k}: falta en el segundo")),
                    }
                }
                y.iter()
                    .find(|(k, _)| x.obtener(k).is_none())
                    .map(|(k, _)| format!("{ruta}.{k}: falta en el primero"))
            }
            _ => (a != b).then(|| format!("{ruta}: {a:?} frente a {b:?}")),
        }
    }
    ir(a, b, "$")
}
