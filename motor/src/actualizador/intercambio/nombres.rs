//! Nombres dentro de `bin/`: dueño ÚNICO de cómo se llaman el ejecutable, el nuevo aún sin
//! colocar, el conservado para volver, la basura y el fallido, y de cómo se reconoce cada clase
//! al limpiar. Nadie más compone estos nombres.
//!
//! Dos clases que no se confunden (antes las dos eran `engram-viejo-*` y se borraban igual):
//! - BASURA (`engram-viejo-<n>`, `engram-fallida-<n>`): se borra en cuanto se pueda.
//! - CONSERVADO (`engram-anterior-<versión>`): el camino de vuelta; solo lo borra la política
//!   explícita de cuántas versiones se guardan.
//!
//! La basura lleva un número libre y no un nombre fijo: en Windows lo apartado no se puede borrar
//! ni sustituir mientras viva un proceso que lo ejecuta (sondeo P0), y la siguiente pasada tiene
//! que poder apartar otro sin chocar con él. El conservado lleva la versión por lo mismo y porque
//! es lo que se le dice al usuario («`bin\engram-anterior-<v>.exe actualizar --recuperar`»).
//!
//! Todos heredan la extensión del ejecutable (`.exe` en Windows): un conservado debe poder
//! lanzarse a mano.
//!
//! Puerta pública: [`Bin`], [`Fichero`], [`MAX_BASURA`].

use super::ErrorIntercambio;
use crate::actualizador::version::Version;
use std::path::{Path, PathBuf};

/// Nombre base del ejecutable (sin extensión).
const BASE: &str = "engram";
/// Prefijo del nuevo aún sin colocar (oculto en POSIX: no es para lanzarlo a mano).
const PREFIJO_NUEVO: &str = ".engram-nuevo-";
/// Prefijo del conservado para volver.
const PREFIJO_CONSERVADO: &str = "engram-anterior-";
/// Prefijo de la basura: un ejecutable desechado. También casa con los que apartaba la versión
/// anterior del instalador (`engram-viejo-<pid>-<ms>`), que siguen siendo basura.
const PREFIJO_VIEJO: &str = "engram-viejo-";
/// Prefijo de la basura: un ejecutable nuevo que falló y se retiró al volver.
const PREFIJO_FALLIDA: &str = "engram-fallida-";

/// Cota de números de basura que se prueban al buscar uno libre. Llegar a ella significa que algo
/// impide limpiar desde hace cientos de pasadas: mejor un error que un bucle sin fin.
pub const MAX_BASURA: u32 = 1000;

/// Un fichero de `bin/`, por su papel. [`Bin::ruta`] lo convierte en ruta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fichero {
    /// `engram[.exe]`: el que lanzan los hooks, el servicio y los clientes MCP.
    Ejecutable,
    /// `.engram-nuevo-<versión>`: el nuevo, ya en la carpeta, aún sin colocar.
    Nuevo(Version),
    /// `engram-anterior-<versión>`: conservado para volver.
    Conservado(Version),
    /// `engram-viejo-<n>`: basura (desechado).
    Viejo(u32),
    /// `engram-fallida-<n>`: basura (nuevo retirado al volver).
    Fallida(u32),
}

/// El nombre del fichero SIN extensión: el que ve el usuario en los mensajes y el que [`Bin::ruta`]
/// completa con la extensión del ejecutable. Un solo sitio para componerlo.
impl std::fmt::Display for Fichero {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ejecutable => f.write_str(BASE),
            Self::Nuevo(v) => write!(f, "{PREFIJO_NUEVO}{v}"),
            Self::Conservado(v) => write!(f, "{PREFIJO_CONSERVADO}{v}"),
            Self::Viejo(n) => write!(f, "{PREFIJO_VIEJO}{n}"),
            Self::Fallida(n) => write!(f, "{PREFIJO_FALLIDA}{n}"),
        }
    }
}

/// Clase de un nombre hallado en `bin/` al limpiar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Clase {
    /// Se borra cuando se pueda.
    Basura,
    /// Un nuevo sin colocar (o su descarga a medias): basura salvo mientras se prepara.
    Nuevo,
    /// Conservado de esa versión.
    Conservado(Version),
}

/// La carpeta `bin/` de una instalación, vista desde su ejecutable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bin {
    carpeta: PathBuf,
    ejecutable: PathBuf,
    /// Extensión con su punto (`.exe`) o vacía.
    extension: String,
}

impl Bin {
    /// La carpeta del ejecutable `ruta`, que debe llamarse `engram` (con o sin extensión).
    ///
    /// # Errors
    /// [`ErrorIntercambio::Ruta`] si la ruta no tiene carpeta o el fichero no se llama `engram`.
    pub fn de_ejecutable(ruta: &Path) -> Result<Bin, ErrorIntercambio> {
        let mal = || ErrorIntercambio::Ruta {
            ruta: ruta.to_path_buf(),
        };
        let carpeta = ruta
            .parent()
            .filter(|c| !c.as_os_str().is_empty())
            .ok_or_else(mal)?;
        if ruta.file_stem().and_then(|s| s.to_str()) != Some(BASE) {
            return Err(mal());
        }
        let extension = match ruta.extension() {
            None => String::new(),
            Some(e) => format!(".{}", e.to_str().ok_or_else(mal)?),
        };
        Ok(Bin {
            carpeta: carpeta.to_path_buf(),
            ejecutable: ruta.to_path_buf(),
            extension,
        })
    }

    /// La carpeta `bin/`.
    pub fn carpeta(&self) -> &Path {
        &self.carpeta
    }

    /// `bin/engram[.exe]`.
    pub fn ejecutable(&self) -> &Path {
        &self.ejecutable
    }

    /// Ruta de un fichero de `bin/`.
    pub fn ruta(&self, fichero: Fichero) -> PathBuf {
        if fichero == Fichero::Ejecutable {
            return self.ejecutable.clone();
        }
        let nombre = format!("{fichero}{}", self.extension);
        self.carpeta.join(nombre)
    }

    /// Dónde debe estar el nuevo de la versión `v` antes de colocarlo (el flujo lo descarga y lo
    /// verifica ahí; [`super::preparar`] copia ahí uno local).
    pub fn nuevo(&self, v: Version) -> PathBuf {
        self.ruta(Fichero::Nuevo(v))
    }

    /// Dónde se conserva el ejecutable de la versión `v`.
    pub fn conservado(&self, v: Version) -> PathBuf {
        self.ruta(Fichero::Conservado(v))
    }

    /// El menor número de basura `n` (1..=[`MAX_BASURA`]) cuyo `engram-viejo-<n>` y
    /// `engram-fallida-<n>` están libres. Un solo contador para las dos: así un plan que solo
    /// necesita un nombre de basura puede elegirlo de cualquiera de las dos clases.
    ///
    /// # Errors
    /// [`ErrorIntercambio::SinNombreLibre`] si todos están ocupados.
    pub fn libre(&self) -> Result<u32, ErrorIntercambio> {
        // `symlink_metadata` y no `exists`: un enlace roto también ocupa el nombre.
        let ocupado = |f: Fichero| std::fs::symlink_metadata(self.ruta(f)).is_ok();
        (1..=MAX_BASURA)
            .find(|&n| !ocupado(Fichero::Viejo(n)) && !ocupado(Fichero::Fallida(n)))
            .ok_or(ErrorIntercambio::SinNombreLibre)
    }

    /// Los conservados que hay en disco, del de versión más alta al más baja. Se reconocen por
    /// el NOMBRE y no por el diario: sirve cuando el diario no se puede leer y aun así hay que
    /// decirle al usuario de dónde reponer `bin/engram`.
    ///
    /// # Errors
    /// El de leer la carpeta: «no hay conservados» y «no se pudo mirar» dan órdenes distintas al
    /// usuario, así que no se confunden.
    pub fn conservados_en_disco(&self) -> std::io::Result<Vec<(Version, PathBuf)>> {
        let nombres = crate::compat_js::nombres_de_carpeta(&self.carpeta)?;
        let mut hallados: Vec<(Version, PathBuf)> = nombres
            .iter()
            .filter_map(|n| match self.clasificar(n) {
                Some(Clase::Conservado(v)) => Some((v, self.carpeta.join(n))),
                Some(Clase::Basura | Clase::Nuevo) | None => None,
            })
            .collect();
        hallados.sort_by_key(|(v, _)| std::cmp::Reverse(*v));
        Ok(hallados)
    }

    /// ¿Se puede escribir en `bin/`? Crea y borra un fichero de sonda con nombre de BASURA
    /// (`engram-viejo-sonda-<pid>`): si el borrado falla, la limpieza lo retira como cualquier
    /// otra basura. Es la precondición del flujo de actualizar: descubrir que `bin/` es de solo
    /// lectura antes de parar el demonio, no después.
    ///
    /// # Errors
    /// [`ErrorIntercambio::Io`] si no se puede crear el fichero.
    pub fn comprobar_escritura(&self) -> Result<(), ErrorIntercambio> {
        let sonda = self
            .carpeta
            .join(format!("{PREFIJO_VIEJO}sonda-{}", std::process::id()));
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&sonda)
            .map_err(|e| ErrorIntercambio::io(&sonda, e))?;
        // Si el borrado falla no es un error de la sonda: lleva nombre de BASURA a propósito y la
        // limpieza la retira en la siguiente pasada.
        let _ = std::fs::remove_file(&sonda);
        Ok(())
    }

    /// La clase de un nombre de `bin/`, o `None` si no es nuestro o no se reconoce (lo
    /// desconocido nunca se toca).
    pub(crate) fn clasificar(&self, nombre: &str) -> Option<Clase> {
        if nombre.starts_with(PREFIJO_VIEJO) || nombre.starts_with(PREFIJO_FALLIDA) {
            return Some(Clase::Basura);
        }
        if nombre.starts_with(PREFIJO_NUEVO) {
            return Some(Clase::Nuevo);
        }
        let texto = nombre
            .strip_prefix(PREFIJO_CONSERVADO)?
            .strip_suffix(self.extension.as_str())?;
        let v = Version::leer(texto).ok()?;
        // Solo la forma canónica: `engram-anterior-v1.2.3` no lo escribimos nosotros.
        (v.to_string() == texto).then_some(Clase::Conservado(v))
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn v(t: &str) -> Version {
        Version::leer(t).unwrap()
    }

    #[test]
    fn nombres_con_y_sin_extension() {
        let w = Bin::de_ejecutable(Path::new("r/bin/engram.exe")).unwrap();
        assert_eq!(w.carpeta(), Path::new("r/bin"));
        assert_eq!(
            w.conservado(v("5.0.0")),
            Path::new("r/bin/engram-anterior-5.0.0.exe")
        );
        assert_eq!(
            w.nuevo(v("5.1.0")),
            Path::new("r/bin/.engram-nuevo-5.1.0.exe")
        );
        assert_eq!(
            w.ruta(Fichero::Viejo(3)),
            Path::new("r/bin/engram-viejo-3.exe")
        );
        assert_eq!(
            w.ruta(Fichero::Fallida(2)),
            Path::new("r/bin/engram-fallida-2.exe")
        );
        let p = Bin::de_ejecutable(Path::new("/r/bin/engram")).unwrap();
        assert_eq!(
            p.conservado(v("5.0.0")),
            Path::new("/r/bin/engram-anterior-5.0.0")
        );
        assert_eq!(p.ruta(Fichero::Ejecutable), Path::new("/r/bin/engram"));
    }

    #[test]
    fn solo_un_ejecutable_llamado_engram_con_carpeta() {
        for malo in ["engram", "r/bin/otro.exe", "r/bin/engram2", ""] {
            assert!(Bin::de_ejecutable(Path::new(malo)).is_err(), "{malo}");
        }
    }

    #[test]
    fn clasifica_solo_lo_propio() {
        let b = Bin::de_ejecutable(Path::new("r/bin/engram.exe")).unwrap();
        assert_eq!(b.clasificar("engram-viejo-1.exe"), Some(Clase::Basura));
        assert_eq!(b.clasificar("engram-viejo-123-456"), Some(Clase::Basura));
        assert_eq!(b.clasificar("engram-fallida-4.exe"), Some(Clase::Basura));
        assert_eq!(b.clasificar(".engram-nuevo-1-2"), Some(Clase::Nuevo));
        assert_eq!(
            b.clasificar(".engram-nuevo-5.1.0.exe.parcial"),
            Some(Clase::Nuevo)
        );
        assert_eq!(
            b.clasificar("engram-anterior-5.0.0.exe"),
            Some(Clase::Conservado(v("5.0.0")))
        );
        for ajeno in [
            "engram.exe",
            "engram-anterior-5.0.0",
            "engram-anterior-v5.0.0.exe",
            "engram-anterior-5.0.exe",
            "hook-stop.js",
        ] {
            assert_eq!(b.clasificar(ajeno), None, "{ajeno}");
        }
    }
}
