//! Dueño y modo de ficheros y carpetas de Unix.
//!
//! Se mira con `lstat`/`stat`, que valen sobre algo que no se puede abrir, y se cambia siempre
//! sobre el descriptor abierto tras comprobar que es lo mismo que se miró.
//!
//! Puerta (del módulo padre): [`Objeto`], [`crear_carpeta`], [`orden_de_posesion`],
//! [`orden_de_cierre`]; y para quien valida otra carpeta privada, [`abrir_sin_seguir`].

use super::decision::{modo_cerrado, uid_de_confianza, Acceso, Dueno};
use super::{Cierre, Forma, Tipo};
use crate::tuberia::usuario::{nombre_de_uid, uid_efectivo};
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

// Los valores de estas banderas cambian con el sistema y, en Linux, también con el procesador.
#[cfg(target_os = "macos")]
mod banderas {
    pub(super) const O_NONBLOCK: i32 = 0x4;
    pub(super) const O_NOFOLLOW: i32 = 0x100;
    pub(super) const O_DIRECTORY: i32 = 0x0010_0000;
}
#[cfg(all(not(target_os = "macos"), target_arch = "aarch64"))]
mod banderas {
    pub(super) const O_NONBLOCK: i32 = 0o4000;
    pub(super) const O_NOFOLLOW: i32 = 0o100_000;
    pub(super) const O_DIRECTORY: i32 = 0o40_000;
}
#[cfg(all(not(target_os = "macos"), not(target_arch = "aarch64")))]
mod banderas {
    pub(super) const O_NONBLOCK: i32 = 0o4000;
    pub(super) const O_NOFOLLOW: i32 = 0o400_000;
    pub(super) const O_DIRECTORY: i32 = 0o200_000;
}

/// Un fichero, carpeta o enlace del que se conocen dueño y modo.
pub(super) struct Objeto {
    ruta: PathBuf,
    seguir: bool,
    meta: Metadata,
}

impl Objeto {
    /// Mira `ruta`; con `seguir` falso, un enlace se mira como tal, no su destino. `_cambiar` es
    /// de Windows: aquí el permiso para cambiar se sabe al cerrar.
    pub(super) fn abrir(ruta: &Path, seguir: bool, _cambiar: bool) -> io::Result<Self> {
        let meta = if seguir {
            fs::metadata(ruta)?
        } else {
            fs::symlink_metadata(ruta)?
        };
        Ok(Self {
            ruta: ruta.to_path_buf(),
            seguir,
            meta,
        })
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "misma firma que en Windows, donde preguntar el tipo puede fallar"
    )]
    pub(super) fn tipo(&self) -> io::Result<Tipo> {
        let t = self.meta.file_type();
        Ok(if t.is_symlink() {
            Tipo::Enlace
        } else if t.is_dir() {
            Tipo::Carpeta
        } else if t.is_file() {
            Tipo::Fichero
        } else {
            Tipo::Otro
        })
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "misma firma que en Windows, donde preguntar el dueño puede fallar"
    )]
    pub(super) fn dueno(&self) -> io::Result<Dueno> {
        let uid = self.meta.uid();
        if uid_de_confianza(uid, uid_efectivo()) {
            return Ok(Dueno::DeConfianza);
        }
        Ok(match nombre_de_uid(uid) {
            Ok(Some(nombre)) => Dueno::OtraCuenta(nombre),
            Ok(None) => Dueno::Huerfano(uid.to_string()),
            // Si no se puede saber si existe, se trata como viva: es lo prudente.
            Err(_) => Dueno::OtraCuenta(uid.to_string()),
        })
    }

    #[expect(
        clippy::unnecessary_wraps,
        reason = "misma firma que en Windows, donde preguntar el acceso puede fallar"
    )]
    pub(super) fn acceso(&self) -> io::Result<Acceso> {
        Ok(if modo_cerrado(self.meta.mode()) {
            Acceso::Cerrado
        } else {
            Acceso::Abierto
        })
    }

    /// Quita los permisos de grupo y otros. Un disco que acepta el cambio y no lo guarda (o que lo
    /// rechaza por no tener permisos) da [`Cierre::SinEfecto`].
    pub(super) fn cerrar(&self, _forma: Forma) -> io::Result<Cierre> {
        let f = OpenOptions::new()
            .read(true)
            // Sin espera: una tubería con nombre colgaría la apertura.
            .custom_flags(banderas::O_NONBLOCK | if self.seguir { 0 } else { banderas::O_NOFOLLOW })
            .open(&self.ruta)?;
        let abierto = f.metadata()?;
        if (abierto.dev(), abierto.ino()) != (self.meta.dev(), self.meta.ino()) {
            return Err(io::Error::other(
                "alguien la cambió por otra mientras se miraba",
            ));
        }
        let privado = Permissions::from_mode(abierto.mode() & 0o7700);
        if let Err(e) = f.set_permissions(privado) {
            // EPERM siendo el dueño, «no admitido» o EINVAL: el disco no guarda permisos.
            let propio = abierto.uid() == uid_efectivo();
            let sin_permisos = no_admitido(&e)
                || e.kind() == io::ErrorKind::InvalidInput
                || (propio && e.kind() == io::ErrorKind::PermissionDenied);
            return if sin_permisos {
                Ok(Cierre::SinEfecto)
            } else {
                Err(e)
            };
        }
        Ok(if modo_cerrado(f.metadata()?.mode()) {
            Cierre::Hecho
        } else {
            Cierre::SinEfecto
        })
    }
}

/// Crea las carpetas que falten hasta `ruta`, cerradas.
pub(super) fn crear_padres(ruta: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(ruta)
}

/// Crea la carpeta ya cerrada (0700 en la propia llamada).
pub(super) fn crear_carpeta(ruta: &Path) -> io::Result<()> {
    DirBuilder::new().mode(0o700).create(ruta)
}

/// Abre la carpeta `ruta` sin seguir un enlace que ocupe su sitio: lo que no sea una carpeta de
/// verdad es un error.
pub(crate) fn abrir_sin_seguir(ruta: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .custom_flags(banderas::O_DIRECTORY | banderas::O_NOFOLLOW)
        .open(ruta)
}

/// ¿Dice `e` que ese disco no admite la operación? La biblioteca estándar no conoce el `ENOTSUP` de
/// macOS, que allí es otro número que `EOPNOTSUPP`.
pub(crate) fn no_admitido(e: &io::Error) -> bool {
    const ENOTSUP_DE_MACOS: i32 = 45;
    e.kind() == io::ErrorKind::Unsupported
        || (cfg!(target_os = "macos") && e.raw_os_error() == Some(ENOTSUP_DE_MACOS))
}

/// La orden que hace al usuario dueño de `ruta` y de lo que contiene. También lo cierra: a un
/// fichero abierto se seguiría llegando por un enlace duro de fuera aunque ya sea del usuario.
pub(super) fn orden_de_posesion(ruta: &Path) -> String {
    let ruta = entre_comillas(ruta);
    format!(
        "sudo chown -R {} {ruta} && chmod -R go-rwx {ruta}",
        uid_efectivo()
    )
}

/// La orden que deja `ruta` solo para el usuario.
pub(super) fn orden_de_cierre(ruta: &Path) -> String {
    format!("chmod go-rwx {}", entre_comillas(ruta))
}

/// Comillas simples de la consola: dentro nada se interpreta, tampoco `$` ni las comillas dobles.
fn entre_comillas(ruta: &Path) -> String {
    format!("'{}'", ruta.display().to_string().replace('\'', "'\\''"))
}
