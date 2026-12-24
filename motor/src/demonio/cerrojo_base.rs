//! La posesión de un corpus por un demonio: cerrojo del sistema operativo sobre un fichero
//! hermano de la base.
//!
//! Por qué existe además del extremo de la tubería ([`super::instancia`]): el extremo y el testigo
//! derivan de usuario + ruta de la base TAL COMO SE ESCRIBIÓ. La misma base alcanzada por otra
//! ruta (enlace simbólico o de directorio, nombre corto 8.3) o por otro usuario da otro extremo y
//! dejaría vivir a dos demonios sobre el mismo fichero, que se pisarían el índice de vectores. El
//! cerrojo se pide sobre el fichero ya canonizado ([`Rutas::cerrojo_de_base`]), así que todas esas
//! rutas coinciden en uno solo.
//!
//! Por qué un cerrojo del sistema y no un fichero marca: el sistema lo suelta cuando el proceso
//! muere, también si muere a la fuerza. Un fichero marca quedaría rancio tras un fallo y
//! bloquearía el arranque siguiente. El fichero que queda en disco no significa nada por sí solo:
//! solo vale el cerrojo que alguien mantiene sobre él (de ahí que esté siempre vacío y que se deje
//! sin borrar: borrarlo permitiría que un segundo demonio cerrara OTRO fichero con el mismo nombre
//! mientras el primero aún lo sostiene).
//!
//! Windows y Linux (WSL) sobre la misma base: ningún cerrojo de un sistema llega al otro, ni los de
//! SQLite, y dos demonios se borran lo guardado sin un solo error. Lo único que ven los dos es quién
//! tiene ABIERTO el fichero para escribir: por eso Windows lo abre sin dejar que nadie más escriba
//! (leerlo sí, para no estorbar a quien copie la carpeta de datos). Si lo tiene Linux, esa apertura
//! se rechaza por uso compartido; si lo tiene Windows, a Linux se le deniega el permiso.
//!
//! Solo lo toma el demonio. La consola, el instalador y los lectores no lo piden: su acceso a la
//! base se coordina con SQLite, no con la posesión del corpus.
//!
//! Sistema de ficheros sin cerrojos (red, algunos montajes): no se puede decidir, y negarse a
//! arrancar dejaría al usuario sin demonio por una limitación que no controla. Decisión del dueño:
//! se avisa en el registro y se sigue sin cerrojo (el extremo sigue cubriendo el caso común).
//!
//! Puerta pública: [`CerrojoDeBase`], [`MOTIVO_BASE_OCUPADA`].

use super::registro::Registro;
use crate::error::ErrorDemonio;
use crate::reintento::{con_reintento, uso_compartido};
use crate::rutas::disco_windows::en_disco_de_windows;
use crate::rutas::Rutas;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::path::Path;

/// El cerrojo tomado: vive lo que vive el demonio que lo guarda y se suelta al caer (también si el
/// proceso muere).
#[derive(Debug)]
pub struct CerrojoDeBase {
    /// Se conserva solo por estar abierto: el cerrojo dura lo que el descriptor.
    _fichero: File,
}

impl CerrojoDeBase {
    /// Toma la posesión de la base `ruta_bd`. `Ok(None)` si el sistema de ficheros no admite
    /// cerrojos (queda dicho en el registro y el demonio sigue sin él).
    ///
    /// # Errors
    /// [`ErrorDemonio::BaseOcupada`] si otro demonio ya tiene el cerrojo de esa base.
    pub fn tomar(ruta_bd: &Path, registro: &Registro) -> Result<Option<Self>, ErrorDemonio> {
        let ruta = Rutas::cerrojo_de_base(ruta_bd);
        let sin_soporte = |causa: &dyn std::fmt::Display| {
            registro.escribir(&format!(
                "[engramd] aviso: no se pudo cerrar la base {} ({causa}); se sigue sin el cerrojo de posesión",
                ruta.display()
            ));
            Ok(None)
        };
        // Un antivirus puede tener abierto un instante el fichero recién creado.
        let fichero = match con_reintento(|| abrir(&ruta)) {
            Ok(f) => f,
            Err(e) if la_tiene_otro(&e, &ruta) => return Err(ocupada()),
            Err(e) => return sin_soporte(&e),
        };
        match fichero.try_lock() {
            Ok(()) => Ok(Some(Self { _fichero: fichero })),
            Err(TryLockError::WouldBlock) => Err(ocupada()),
            Err(TryLockError::Error(e)) => sin_soporte(&e),
        }
    }
}

/// Lo que se dice, en el registro del demonio y a quien lo lanzó, cuando otro tiene la base.
pub const MOTIVO_BASE_OCUPADA: &str = "esta base ya la sirve otro demonio de Engram, por otra ruta, con otro usuario o desde el otro sistema (Windows y Linux en WSL); no se abre dos veces";

fn ocupada() -> ErrorDemonio {
    ErrorDemonio::BaseOcupada(MOTIVO_BASE_OCUPADA.to_string())
}

/// ¿El fallo al abrir el cerrojo dice que lo tiene otro demonio, y no que aquí no se pueda cerrar?
fn la_tiene_otro(e: &std::io::Error, ruta: &Path) -> bool {
    uso_compartido(e) || (e.kind() == ErrorKind::PermissionDenied && en_disco_de_windows(ruta))
}

/// `FILE_SHARE_READ`: mientras esté abierto, los demás solo pueden abrirlo para leer.
#[cfg(windows)]
const SOLO_DEJAR_LEER: u32 = 1;

/// Abre (o crea) el fichero del cerrojo, en Windows sin dejar que otro lo abra para escribir. Si lo
/// creó otro usuario y no se puede escribir, vale abrirlo de solo lectura: el cerrojo consultivo no
/// necesita escribir. En un disco de Windows visto desde Linux no vale: el permiso denegado es la
/// única señal de que lo tiene un demonio de Windows, y leerlo sí se puede.
fn abrir(ruta: &Path) -> std::io::Result<File> {
    let mut lectura = OpenOptions::new();
    lectura.read(true);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut lectura, SOLO_DEJAR_LEER);
    let mut escritura = lectura.clone();
    escritura.write(true).create(true).truncate(false);
    match escritura.open(ruta) {
        Err(e) if e.kind() == ErrorKind::PermissionDenied && !en_disco_de_windows(ruta) => {
            lectura.open(ruta)
        }
        otro => otro,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn registro(dir: &Path) -> Registro {
        Registro::nuevo(dir.join("daemon.log"), false)
    }

    /// Un segundo cerrojo sobre la misma base se niega mientras el primero vive, y se concede
    /// cuando cae: lo que ve un demonio que arranca tras morir el anterior.
    #[test]
    fn el_segundo_se_niega_y_tras_soltar_el_primero_se_concede() {
        let dir = std::env::temp_dir().join(format!("engram-cerrojo-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bd = dir.join("memories.db");
        let reg = registro(&dir);
        let primero = CerrojoDeBase::tomar(&bd, &reg).unwrap();
        assert!(primero.is_some());
        let e = CerrojoDeBase::tomar(&bd, &reg).unwrap_err();
        assert!(matches!(e, ErrorDemonio::BaseOcupada(_)), "{e}");
        drop(primero);
        assert!(CerrojoDeBase::tomar(&bd, &reg).unwrap().is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Un demonio de Linux (WSL) solo se nota en Windows por tener el fichero abierto, sin cerrojo
    /// alguno, y él solo nota al de Windows porque no le deja abrirlo para escribir. Leerlo sí se
    /// puede con el demonio en marcha: si no, copiar la carpeta de datos fallaría.
    #[cfg(windows)]
    #[test]
    fn el_fichero_abierto_desde_otro_sistema_es_una_base_ocupada() {
        let dir = std::env::temp_dir().join(format!("engram-cerrojo-wsl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bd = dir.join("memories.db");
        let reg = registro(&dir);
        let ruta = Rutas::cerrojo_de_base(&bd);
        let como_linux = || {
            let mut o = OpenOptions::new();
            o.read(true).write(true).create(true).truncate(false);
            o.open(&ruta)
        };
        let de_linux = como_linux().unwrap();
        let e = CerrojoDeBase::tomar(&bd, &reg).unwrap_err();
        assert!(matches!(e, ErrorDemonio::BaseOcupada(_)), "{e}");
        drop(de_linux);
        let tomado = CerrojoDeBase::tomar(&bd, &reg).unwrap();
        assert!(tomado.is_some());
        assert!(uso_compartido(&como_linux().unwrap_err()));
        std::fs::copy(&ruta, dir.join("copia")).unwrap();
        drop(tomado);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
