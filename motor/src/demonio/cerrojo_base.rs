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
//! Solo lo toma el demonio. La consola, el instalador y los lectores no lo piden: su acceso a la
//! base se coordina con SQLite, no con la posesión del corpus.
//!
//! Sistema de ficheros sin cerrojos (red, algunos montajes): no se puede decidir, y negarse a
//! arrancar dejaría al usuario sin demonio por una limitación que no controla. Decisión del dueño:
//! se avisa en el registro y se sigue sin cerrojo (el extremo sigue cubriendo el caso común).
//!
//! Puerta pública: [`CerrojoDeBase`].

use super::registro::Registro;
use crate::error::ErrorDemonio;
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
        let fichero = match abrir(&ruta) {
            Ok(f) => f,
            Err(e) => return sin_soporte(&e),
        };
        match fichero.try_lock() {
            Ok(()) => Ok(Some(Self { _fichero: fichero })),
            Err(TryLockError::WouldBlock) => Err(ErrorDemonio::BaseOcupada(
                "esta base ya la sirve otro demonio de Engram por otra ruta o con otro usuario; no se abre dos veces"
                    .to_string(),
            )),
            Err(TryLockError::Error(e)) => sin_soporte(&e),
        }
    }
}

/// Abre (o crea) el fichero del cerrojo. Si lo creó otro usuario y no se puede escribir, vale
/// abrirlo de solo lectura: el cerrojo consultivo no necesita escribir.
fn abrir(ruta: &Path) -> std::io::Result<File> {
    match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(ruta)
    {
        Err(e) if e.kind() == ErrorKind::PermissionDenied => {
            OpenOptions::new().read(true).open(ruta)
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
}
