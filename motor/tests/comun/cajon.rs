//! Dueño ÚNICO del cajón de las pruebas que lanzan el ejecutable `engram` como proceso: una carpeta
//! temporal con `ws/` (directorio de trabajo) y `tmp/`, el ejecutable COPIADO dentro (lo que decide
//! la raíz de una instalación es dónde está el binario en marcha, no el del `target/`) y la orden
//! ya aislada por `comun::entorno`.
//!
//! Por qué un módulo propio: cinco ficheros de pruebas montaban a mano el mismo andamiaje (carpeta,
//! copia del ejecutable, marcador de raíz, entorno aislado, `ENGRAM_DAEMON=0`, comprobación de
//! confinamiento) y cada copia derivaba por su lado; si cambia el marcador de la raíz o el
//! aislamiento, cambia aquí y en ningún otro sitio. Lo usa solo el crate `engram` (necesita
//! `CARGO_BIN_EXE_engram`, que el llamador pasa como ruta), pero vive en `comun` y no en un módulo
//! propio de `engram/tests/` porque el `dead_code` esperado de `comun` ya cubre que cada binario
//! use solo parte de él; un módulo aparte tendría que declarar esa excepción por su cuenta y
//! fallaría en los binarios que lo usaran entero.

use super::proceso::{ejecutar_con_plazo, nombre_exe, PLAZO_ORDEN};
use super::{dir_temporal, entorno, Limpieza};
use engram_motor::rutas::instalacion;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Carpeta temporal de una prueba con `ws/` y `tmp/`, que se borra al soltarse (también si la
/// prueba falla; en Windows un fichero abierto no se borra, así que quien abra ficheros dentro
/// debe soltarlos antes: declara el `Cajon` ANTES que ellos).
pub struct Cajon {
    _limpieza: Limpieza,
    /// Carpeta del cajón.
    pub cajon: PathBuf,
}

impl Cajon {
    /// Cajón nuevo y limpio con `ws/` y `tmp/` creadas.
    pub fn nuevo(nombre: &str) -> Cajon {
        let cajon = dir_temporal(nombre);
        for d in ["ws", "tmp"] {
            std::fs::create_dir_all(cajon.join(d)).unwrap();
        }
        Cajon {
            _limpieza: Limpieza(cajon.clone()),
            cajon,
        }
    }

    /// Directorio de trabajo de las órdenes.
    pub fn ws(&self) -> PathBuf {
        self.cajon.join("ws")
    }

    /// Temporal propio de las órdenes.
    pub fn tmp(&self) -> PathBuf {
        self.cajon.join("tmp")
    }

    /// Raíz de la instalación fabricada por [`Cajon::instalar`].
    pub fn raiz(&self) -> PathBuf {
        self.cajon.join("raiz")
    }

    /// Base de datos del cajón que NO existe hasta que algo la cree: a donde apunta
    /// `MCP_MEMORY_DB`, de modo que una orden que se saltara su `--db` caería aquí y no en la
    /// instalación real.
    pub fn base(&self) -> PathBuf {
        self.cajon.join("base").join("memories.db")
    }

    /// Copia el ejecutable `origen` a `<cajon>/<carpeta>/` y devuelve su ruta.
    pub fn colocar(&self, origen: &str, carpeta: &str) -> PathBuf {
        copiar_ejecutable(origen, &self.cajon.join(carpeta))
    }

    /// Instalación 5.0 fabricada en [`Cajon::raiz`] (ver [`instalar_en`]). Devuelve la ruta del
    /// ejecutable instalado.
    pub fn instalar(&self, origen: &str) -> PathBuf {
        instalar_en(&self.raiz(), origen)
    }

    /// Orden de `exe` con el entorno aislado del cajón, `ws/` como directorio de trabajo y sin
    /// auto-arranque de demonio. Sin argumentos ni base: los pone quien la completa.
    pub fn orden(&self, exe: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut orden = entorno::aislada(exe, &self.cajon, &self.tmp());
        // `ENGRAM_DEMONIO_PRUEBAS`: la puerta de pruebas del demonio («ninguno»: jamás el servicio
        // del usuario). También fija en «sin problema» el aviso de arranque de la salud, que en
        // Windows miraría `wscript.exe` y el registro reales del equipo (ver `salud::arranque`).
        orden
            .current_dir(self.ws())
            .env("ENGRAM_DAEMON", "0")
            .env("ENGRAM_DEMONIO_PRUEBAS", "ninguno");
        orden
    }

    /// Ejecuta una orden ya armada con plazo, tras comprobar que ninguna variable de ruta apunta
    /// fuera del cajón (la red que atrapa un caso que reapunte la base o el hogar a un sitio ajeno).
    pub fn ejecutar(&self, mut orden: Command, entrada: Option<&[u8]>) -> Output {
        entorno::comprobar_confinado(&orden, &self.cajon);
        ejecutar_con_plazo(&mut orden, entrada, PLAZO_ORDEN)
    }

    /// `exe args...` con la base del cajón inexistente. Es el caso común de las pruebas de órdenes.
    pub fn lanzar(&self, exe: &Path, args: &[&str]) -> Output {
        self.lanzar_con(exe, args, &[], None)
    }

    /// Como [`Cajon::lanzar`] con variables `extra` (pisan a las de la política) y `entrada` por la
    /// entrada estándar.
    pub fn lanzar_con(
        &self,
        exe: &Path,
        args: &[&str],
        extra: &[(&str, &str)],
        entrada: Option<&[u8]>,
    ) -> Output {
        let mut orden = self.orden(exe);
        orden.args(args).env("MCP_MEMORY_DB", self.base());
        for (k, v) in extra {
            orden.env(k, v);
        }
        self.ejecutar(orden, entrada)
    }
}

/// Copia el ejecutable `origen` a `dir/` (la crea) con su nombre de la plataforma y devuelve su ruta.
/// Copia y no enlace: hay pruebas que alteran el instalado, y un enlace alteraría el del `target/`.
fn copiar_ejecutable(origen: &str, dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let destino = dir.join(nombre_exe());
    std::fs::copy(origen, &destino).unwrap();
    destino
}

/// Instalación 5.0 fabricada en `raiz`: `<raiz>/bin/engram` más el marcador que escribe el
/// instalador (su único dueño es `instalacion::marcar`; aquí no se reescribe a mano). Desde ella el
/// ejecutable resuelve su raíz por el marcador y, sin repositorio, lanza su propio demonio. Devuelve
/// la ruta del ejecutable instalado. La usan [`Cajon::instalar`] y los arneses que llevan su propio
/// cajón (los de paridad, para el demonio real).
///
/// Si `raiz` ya tiene su ejecutable, la reutiliza sin copiar nada: un caso de varias llamadas pide
/// la instalación en cada una, y el demonio que arrancó la primera corre desde ese ejecutable (en
/// Windows no se puede sobrescribir un ejecutable en uso).
pub fn instalar_en(raiz: &Path, origen: &str) -> PathBuf {
    let instalado = raiz.join("bin").join(nombre_exe());
    if instalado.is_file() {
        return instalado;
    }
    let exe = copiar_ejecutable(origen, &raiz.join("bin"));
    instalacion::marcar(raiz).unwrap();
    exe
}
