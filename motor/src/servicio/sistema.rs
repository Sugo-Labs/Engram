//! La frontera estrecha entre calcular y tocar el sistema.
//!
//! Los artefactos (texto y rutas) se calculan sin tocar nada; aplicarlos (escribir ficheros,
//! lanzar `reg`, `systemctl` o `launchctl`, hablar con el demonio) pasa SOLO por [`Sistema`]. En
//! producción lo implementa `SistemaReal`; en las pruebas, un doble que anota lo que se le pide.
//! Por eso ninguna prueba necesita (ni puede) tocar el registro de Windows, la carpeta de
//! configuración del usuario ni el demonio en marcha.
//!
//! Cada método es una de las operaciones que hacía `base.js` con `fs`, `spawnSync` o el cliente de
//! la tubería, con el mismo orden de llamada en los servicios.
//!
//! Puerta pública: [`Sistema`], [`Ejecucion`].

use crate::compat_js::recortar_js;
use crate::error::ErrorServicio;
use crate::json::Valor;
use std::path::Path;

/// Resultado de lanzar un programa del sistema (el `_run` de `base.js`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ejecucion {
    /// Código de salida; `None` si no terminó con código (señal, tiempo agotado, no se lanzó).
    pub status: Option<i32>,
    /// Salida estándar.
    pub stdout: String,
    /// Error estándar; si no se pudo lanzar, la causa.
    pub stderr: String,
    /// El programa no existe (`ENOENT`): permite un error accionable (p. ej. sin `systemctl`).
    pub no_encontrado: bool,
}

impl Ejecucion {
    /// Terminó con código 0.
    pub fn ok(&self) -> bool {
        self.status == Some(0)
    }

    /// `(stderr || stdout).trim()`: lo que se enseña como causa de un fallo.
    pub fn detalle(&self) -> String {
        let base = if self.stderr.is_empty() {
            &self.stdout
        } else {
            &self.stderr
        };
        recortar_js(base).to_string()
    }
}

/// Todo lo que el servicio hace fuera de calcular texto.
pub trait Sistema {
    /// Lanza `programa` con `args`, SIN shell y con argumentos fijos, y espera a que termine
    /// (con un tope de tiempo). Nunca falla: un programa ausente o un tiempo agotado se
    /// describen en la [`Ejecucion`].
    fn ejecutar(&self, programa: &str, args: &[String]) -> Ejecucion;

    /// Escribe `contenido` (UTF-8, sin marca de orden de bytes, tal cual) en `ruta`,
    /// reemplazando lo que hubiera.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::Escritura`] si no se puede crear o escribir el fichero.
    fn escribir_fichero(&self, ruta: &Path, contenido: &str) -> Result<(), ErrorServicio>;

    /// Crea `ruta` y sus padres (como `mkdir -p`).
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::Escritura`] si no se puede crear alguna carpeta.
    fn crear_carpetas(&self, ruta: &Path) -> Result<(), ErrorServicio>;

    /// Borra el fichero `ruta`; que ya no exista no es un error.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::Escritura`] si el borrado falla por un motivo distinto de que ya no exista.
    fn borrar_fichero(&self, ruta: &Path) -> Result<(), ErrorServicio>;

    /// ¿Existe `ruta`?
    fn existe(&self, ruta: &Path) -> bool;

    /// Contenido de texto de `ruta` (con tope de tamaño), o `None` si no se puede leer. Solo lo
    /// usa el reconocimiento de DE QUIÉN es una entrada de arranque ya registrada (la unidad de
    /// systemd y el plist citan su raíz). Por defecto no sabe leer: quien no lo implementa hace
    /// que la entrada se trate como propia, que es el comportamiento anterior (ante la duda no se
    /// acusa a otra instalación).
    fn leer_fichero(&self, _ruta: &Path) -> Option<String> {
        None
    }

    /// UID de Unix del usuario, para el dominio `gui/<uid>` de `launchctl`. Error en Windows.
    ///
    /// # Errors
    ///
    /// [`ErrorServicio::SinUid`] en Windows, que no tiene UID.
    fn uid(&self) -> Result<u32, ErrorServicio>;

    /// `admin.status` del demonio vivo, SIN arrancarlo (`status` informa del estado actual, no
    /// lo altera). `None` si no responde por cualquier motivo.
    fn consultar_demonio(&self) -> Option<Valor>;

    /// Pide al demonio un apagado limpio (`admin.shutdown`). `false` si no había demonio que
    /// apagar o cerró la conexión antes de responder (en ambos casos no hay proceso limpio que
    /// apagar; el llamador decide el respaldo).
    fn apagar_demonio(&self, motivo: &str) -> bool;

    /// Termina el proceso `pid` (el demonio que no atendió el apagado limpio y declaró su PID) y
    /// confirma que ha muerto. `false` si no había tal proceso o no se pudo terminar. El dueño de
    /// cómo se termina un proceso es `crate::proceso::terminar`; aquí solo se cruza la frontera.
    fn terminar_proceso(&self, pid: u32) -> bool;
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_detalle_prefiere_stderr_y_recorta() {
        let e = Ejecucion {
            status: Some(1),
            stdout: "salida".into(),
            stderr: "  fallo \r\n".into(),
            no_encontrado: false,
        };
        assert_eq!(e.detalle(), "fallo");
        let solo_stdout = Ejecucion {
            stderr: String::new(),
            ..e
        };
        assert_eq!(solo_stdout.detalle(), "salida");
    }

    #[test]
    fn solo_el_codigo_cero_es_ok() {
        assert!(Ejecucion {
            status: Some(0),
            ..Default::default()
        }
        .ok());
        assert!(!Ejecucion::default().ok());
    }
}
