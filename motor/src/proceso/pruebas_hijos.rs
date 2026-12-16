//! Ayudantes de las pruebas de `proceso`: lanzar como proceso hijo una prueba concreta del propio
//! binario de pruebas. Así las pruebas tienen hijos y nietos REALES sin programas externos y sin
//! tocar ningún proceso que no hayan creado ellas.
//!
//! La prueba-hijo solo actúa si encuentra la [`MARCA`] en su directorio de trabajo: un
//! `cargo test -- --ignored` suelto no la ejecuta de verdad (alguna sale con `exit`).

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Fichero que la prueba-hijo busca en su directorio de trabajo.
pub const MARCA: &str = "es-hijo";

/// ¿Corre esta prueba como hijo de otra?
pub fn es_hijo() -> bool {
    Path::new(MARCA).exists()
}

/// Argumentos que ejecutan SOLO la prueba ignorada `prueba` (ruta completa) del binario de pruebas.
pub fn argumentos_de_hijo(prueba: &str) -> [String; 4] {
    [
        "--ignored".to_string(),
        "--exact".to_string(),
        prueba.to_string(),
        "--nocapture".to_string(),
    ]
}

/// Deja la marca en `dir` y devuelve la orden que lanza la prueba-hijo `prueba` allí, sin entrada
/// ni salidas (nadie las lee; una tubería sin lector bloquearía al hijo).
pub fn orden_de_hijo(prueba: &str, dir: &Path) -> Command {
    std::fs::write(dir.join(MARCA), "").unwrap();
    let mut orden = Command::new(std::env::current_exe().unwrap());
    orden
        .args(argumentos_de_hijo(prueba))
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    orden
}

/// Espera, como mucho `tope`, a que exista `ruta` y devuelve su contenido. Los hijos escriben con
/// fichero temporal y renombrado, así que lo que se lee está completo.
pub fn esperar_fichero(ruta: &Path, tope: Duration) -> String {
    let inicio = Instant::now();
    loop {
        if let Ok(t) = std::fs::read_to_string(ruta) {
            return t;
        }
        assert!(
            inicio.elapsed() < tope,
            "no apareció {} en {tope:?}",
            ruta.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}
