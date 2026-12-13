//! Registro del demonio (`daemon.log`): línea con marca de tiempo, copia a stderr y rotación.
//!
//! Porte de `src/daemon/log.js`. Formato de línea: `<ISO 8601 UTC con milisegundos y Z> <mensaje>`.
//!
//! Decisiones que conserva de Node, con su porqué:
//!
//! - Cada escritura abre el fichero, añade y cierra (no se mantiene abierto): la rotación
//!   renombra el fichero y en Windows no se puede renombrar uno abierto; además un antivirus o un
//!   indexador que lo agarre un instante no deja al demonio con un descriptor colgado.
//! - Escribir NUNCA falla hacia quien llama. Un demonio no puede morir ni bloquearse por no poder
//!   anotar una línea. Un error «estructural» (carpeta ausente, sin permisos, sistema de ficheros
//!   de solo lectura...) apaga el fichero para el resto de la vida del proceso y se sigue por
//!   stderr; cualquier otro error pierde solo esa línea.
//! - Rotación por tamaño (5 MiB), con UNA generación (`daemon.log.1`, que se sobrescribe): un
//!   log sin tope llenaría el disco de una máquina que lleva meses encendida. El contador de bytes
//!   se calcula una vez con el tamaño real y luego se lleva en memoria. Si el `rename` falla
//!   (carrera con un antivirus) se sigue en el fichero vigente.
//!
//! Lo que mejora: el mensaje es una línea. Un texto con saltos intermedios se escribe tal cual
//! (como Node con los `Error`), pero los saltos finales se recortan y nunca se escribe un
//! mensaje vacío sin marca de tiempo.
//!
//! JAMÁS se escribe el testigo de autenticación: quien llama no tiene acceso a él en este módulo.
//!
//! Puerta pública: [`Registro`], [`UMBRAL_ROTACION`].

use crate::compat_js::{ahora_ms, iso_desde_ms};
use crate::sincro::bloquear;
use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, TryLockError};

/// Umbral de rotación del fichero: 5 MiB.
pub const UMBRAL_ROTACION: u64 = 5 * 1024 * 1024;

struct Destino {
    ruta: PathBuf,
    /// Bytes escritos en el fichero vigente; `None` = por calcular con el tamaño real.
    bytes: Option<u64>,
    /// `false` tras un error estructural: se sigue solo por stderr.
    activo: bool,
}

/// Escritor del log de un demonio. Un fichero = un escritor: lo posee el estado del demonio.
pub struct Registro {
    destino: Mutex<Destino>,
    a_stderr: bool,
    umbral: u64,
}

impl Registro {
    /// Registro sobre `ruta` (`daemon.log`). `a_stderr` replica cada línea por la salida de
    /// errores (el servicio de arranque la redirige a su propio fichero); las pruebas lo apagan.
    pub fn nuevo(ruta: PathBuf, a_stderr: bool) -> Self {
        Self::con_umbral(ruta, a_stderr, UMBRAL_ROTACION)
    }

    /// Como [`Registro::nuevo`] con un umbral de rotación propio (pruebas de rotación).
    pub fn con_umbral(ruta: PathBuf, a_stderr: bool, umbral: u64) -> Self {
        Self {
            destino: Mutex::new(Destino {
                ruta,
                bytes: None,
                activo: true,
            }),
            a_stderr,
            umbral,
        }
    }

    /// Ruta del fichero de log.
    pub fn ruta(&self) -> PathBuf {
        bloquear(&self.destino).ruta.clone()
    }

    /// Escribe una línea. No falla nunca.
    pub fn escribir(&self, mensaje: &str) {
        let linea = self.preparar(mensaje);
        self.anotar(&linea, &mut bloquear(&self.destino));
    }

    /// Como [`Registro::escribir`] pero SIN esperar el cerrojo: para el gancho de pánico.
    ///
    /// Un pánico dentro de la sección crítica de `escribir` desenrolla con el cerrojo tomado y el
    /// gancho corre ANTES de soltarlo, en el mismo hilo; `Mutex` no es reentrante y esperarlo
    /// colgaría el hilo para siempre. Con el cerrojo tomado por otro hilo, la línea se pierde del
    /// fichero pero sale por stderr (que se escribe siempre aquí): perder el rastro del fichero es
    /// mejor que no poder terminar el desenrollado.
    pub fn escribir_sin_bloqueo(&self, mensaje: &str) {
        let linea = self.preparar(mensaje);
        match self.destino.try_lock() {
            Ok(mut d) => self.anotar(&linea, &mut d),
            // Envenenado = un pánico previo dejó el cerrojo suelto: se sigue con el contenido,
            // como en [`bloquear`].
            Err(TryLockError::Poisoned(p)) => self.anotar(&linea, &mut p.into_inner()),
            Err(TryLockError::WouldBlock) => {
                // Sin cerrojo no hay fichero: si `a_stderr` ya la escribió en `preparar`, no se repite.
                if !self.a_stderr {
                    let _ = std::io::stderr().write_all(linea.as_bytes());
                }
            }
        }
    }

    /// Compone la línea con su marca de tiempo y la replica por stderr si toca. Va FUERA de la
    /// sección crítica: así lo que pueda fallar al formatear no ocurre con el cerrojo tomado.
    fn preparar(&self, mensaje: &str) -> String {
        let texto = mensaje.trim_end_matches('\n');
        let linea = format!("{} {texto}\n", iso_desde_ms(ahora_ms()));
        if self.a_stderr {
            // Sin `eprint!`: este entra en pánico si stderr está cerrado, y un demonio
            // desligado puede arrancar sin él.
            let _ = std::io::stderr().write_all(linea.as_bytes());
        }
        linea
    }

    /// Añade `linea` al fichero bajo el cerrojo ya tomado. Toda la aritmética es saturada: con
    /// `overflow-checks` una suma que desborda sería un pánico CON el cerrojo tomado, y el
    /// contador de bytes solo decide cuándo rotar (saturar a `u64::MAX` rota, que es lo seguro).
    fn anotar(&self, linea: &str, d: &mut Destino) {
        if !d.activo {
            return;
        }
        let ancho = linea.len() as u64;
        let actuales = match d.bytes {
            Some(b) => b,
            None => std::fs::metadata(&d.ruta).map(|m| m.len()).unwrap_or(0),
        };
        d.bytes = Some(actuales);
        if actuales.saturating_add(ancho) > self.umbral {
            // Rotar ANTES de escribir; si falla (carrera con el antivirus), se sigue en el vigente.
            if std::fs::rename(&d.ruta, rotado(&d.ruta)).is_ok() {
                d.bytes = Some(0);
            }
        }
        match OpenOptions::new().create(true).append(true).open(&d.ruta) {
            Ok(mut f) => match f.write_all(linea.as_bytes()) {
                Ok(()) => d.bytes = Some(d.bytes.unwrap_or(0).saturating_add(ancho)),
                // Error transitorio: se pierde esta línea y se recalcula el tamaño la próxima vez.
                Err(_) => d.bytes = None,
            },
            Err(e) => {
                if es_estructural(e.kind()) {
                    d.activo = false;
                } else {
                    d.bytes = None;
                }
            }
        }
    }
}

/// `daemon.log` -> `daemon.log.1`.
fn rotado(ruta: &Path) -> PathBuf {
    let mut nombre = ruta.as_os_str().to_os_string();
    nombre.push(".1");
    PathBuf::from(nombre)
}

/// Errores que no se arreglan reintentando (el fichero nunca se podrá escribir).
fn es_estructural(tipo: ErrorKind) -> bool {
    matches!(
        tipo,
        ErrorKind::NotFound
            | ErrorKind::PermissionDenied
            | ErrorKind::ReadOnlyFilesystem
            | ErrorKind::NotADirectory
            | ErrorKind::IsADirectory
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn carpeta(nombre: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("engram-registro-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn formato_de_linea_y_recorte_de_saltos() {
        let d = carpeta("formato");
        let r = Registro::nuevo(d.join("daemon.log"), false);
        r.escribir("[engramd] hola\n\n");
        r.escribir("segunda");
        let texto = std::fs::read_to_string(d.join("daemon.log")).unwrap();
        let lineas: Vec<&str> = texto.lines().collect();
        assert_eq!(lineas.len(), 2);
        // 2026-11-29T10:00:00.000Z + espacio + mensaje
        assert!(lineas[0].ends_with(" [engramd] hola"), "{}", lineas[0]);
        assert_eq!(lineas[0].as_bytes()[24], b' ');
        assert!(lineas[0].as_bytes()[..4].iter().all(u8::is_ascii_digit));
        assert!(lineas[1].ends_with(" segunda"));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn rota_a_una_sola_generacion() {
        let d = carpeta("rota");
        let r = Registro::con_umbral(d.join("daemon.log"), false, 200);
        for i in 0..30 {
            r.escribir(&format!("linea de relleno numero {i}"));
        }
        assert!(d.join("daemon.log.1").exists());
        assert!(!d.join("daemon.log.2").exists());
        let vigente = std::fs::metadata(d.join("daemon.log")).unwrap().len();
        assert!(vigente <= 200, "{vigente}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn un_error_estructural_apaga_el_fichero_sin_fallar() {
        let d = carpeta("estructural");
        // La ruta del log es una carpeta: abrirla para añadir da un error estructural.
        let r = Registro::nuevo(d.clone(), false);
        r.escribir("no cabe");
        r.escribir("ni esta");
        assert!(!bloquear(&r.destino).activo);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn carpeta_ausente_no_hace_pasar_nada() {
        let d = carpeta("ausente");
        let r = Registro::nuevo(d.join("no-existe").join("daemon.log"), false);
        r.escribir("a ninguna parte");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Corre `f` en otro hilo con tope de tiempo: un cuelgue es un fallo de la prueba, no de la suite.
    fn con_tope(f: impl FnOnce() + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            f();
            let _ = tx.send(());
        });
        assert!(
            rx.recv_timeout(std::time::Duration::from_secs(10)).is_ok(),
            "el hilo se colgó"
        );
    }

    #[test]
    fn la_via_del_gancho_no_se_cuelga_con_el_cerrojo_tomado() {
        let d = carpeta("sin-bloqueo");
        let r = std::sync::Arc::new(Registro::nuevo(d.join("daemon.log"), false));
        let r2 = std::sync::Arc::clone(&r);
        con_tope(move || {
            // El mismo hilo ya tiene el cerrojo: justo el caso de un pánico dentro de `escribir`.
            let _tomado = bloquear(&r2.destino);
            r2.escribir_sin_bloqueo("con el cerrojo tomado");
        });
        // Con el cerrojo tomado la línea no llega al fichero (sale por stderr)...
        assert!(!d.join("daemon.log").exists());
        // ...y suelto, la misma vía sí escribe.
        r.escribir_sin_bloqueo("cerrojo libre");
        let texto = std::fs::read_to_string(d.join("daemon.log")).unwrap();
        assert!(texto.trim_end().ends_with(" cerrojo libre"), "{texto}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn la_via_del_gancho_sigue_con_un_cerrojo_envenenado() {
        let d = carpeta("veneno");
        let r = std::sync::Arc::new(Registro::nuevo(d.join("daemon.log"), false));
        let r2 = std::sync::Arc::clone(&r);
        let previo = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let _ = std::thread::spawn(move || {
            let _g = r2.destino.lock();
            std::panic::panic_any("envenena");
        })
        .join();
        std::panic::set_hook(previo);
        assert!(r.destino.is_poisoned());
        r.escribir_sin_bloqueo("tras el veneno");
        let texto = std::fs::read_to_string(d.join("daemon.log")).unwrap();
        assert!(texto.trim_end().ends_with(" tras el veneno"), "{texto}");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn el_contador_de_bytes_satura_en_vez_de_desbordar() {
        let d = carpeta("satura");
        let r = Registro::con_umbral(d.join("daemon.log"), false, 100);
        bloquear(&r.destino).bytes = Some(u64::MAX);
        // Con `overflow-checks` una suma sin saturar sería un pánico bajo el cerrojo.
        r.escribir("linea");
        assert!(d.join("daemon.log").exists());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
