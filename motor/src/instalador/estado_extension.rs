//! Estado de la extensión de VS Code de SUGO Engram en un editor, respecto a la versión del propio
//! ejecutable: dueño ÚNICO de esa comparación. De él salen la decisión de instalar, el aviso de la
//! salud y la desinstalación.
//!
//! Por qué se compara con la versión del ejecutable: la extensión es una VSIX por plataforma con la
//! versión del motor y debe quedar igual que él.
//!
//! Cinco casos, porque no todo lo «anterior» pesa igual. La extensión de la 4.x es de arquitectura
//! Node y es DAÑINA con la 5.0: en cuanto tiene localizada la carpeta 4.x, cualquier acción del
//! usuario arranca el demonio de Node y sus botones de reparar vuelven a cablear la 4.x, es decir,
//! puede deshacer el relevo (que deja la carpeta 4.x intacta a propósito). Una 5.x más vieja que el
//! motor, en cambio, es inofensiva.
//!
//! Por editor manda la versión MÁS ALTA que haya en su carpeta (VS Code deja las carpetas viejas
//! al actualizar, y si convive una más nueva manda ella).
//!
//! Puerta pública: [`Estado`], [`Situacion`], [`situacion_en`], [`estado_en`], [`estado_de`],
//! [`esta_instalada`], [`ID_EXTENSION`], [`PRIMERA_COMPATIBLE`].

use super::editores::extensiones_de;
use crate::actualizador::Version;
use std::path::{Path, PathBuf};

/// Prefijo (en minúsculas) de la carpeta de la extensión de Engram.
const PREFIJO: &str = "sugo-labs.sugo-engram-";

/// Identificador de la extensión para las órdenes de consola de los editores.
pub const ID_EXTENSION: &str = "sugo-labs.sugo-engram";

/// Primera versión de la extensión que habla con el motor Rust. Cualquier anterior es de la
/// arquitectura Node: no funciona con la 5.0 y es dañina (ver la cabecera).
pub const PRIMERA_COMPATIBLE: Version = Version::nueva(5, 0, 0);

/// Qué hay de la extensión en un editor, comparado con la versión del ejecutable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Estado {
    /// No hay ninguna.
    Ausente,
    /// De la 4.x (anterior a [`PRIMERA_COMPATIBLE`]): dañina. Lleva su versión.
    Obsoleta(Version),
    /// 5.x más vieja que el ejecutable: inofensiva. Lleva su versión.
    Anterior(Version),
    /// La más alta es la del ejecutable.
    AlDia,
    /// La más alta es posterior (lleva su versión): nunca se retrocede.
    Posterior(Version),
}

impl Estado {
    /// ¿Hay que intentar poner la del ejecutable? Todo salvo al día o posterior.
    pub fn necesita_instalar(&self) -> bool {
        !matches!(self, Estado::AlDia | Estado::Posterior(_))
    }
}

/// El estado y la carpeta de la extensión más alta (la que lo decide), si hay alguna.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Situacion {
    /// El estado.
    pub estado: Estado,
    /// Carpeta de la versión más alta; `None` si está ausente.
    pub carpeta: Option<PathBuf>,
}

/// Situación de la extensión en la carpeta `extensions` de un editor. Una versión ilegible (ceros a
/// la izquierda, desbordes) se ignora: no es una extensión que se pueda situar.
pub fn situacion_en(extensiones: &Path, propia: Version) -> Situacion {
    let mas_alta = extensiones_de(extensiones, PREFIJO)
        .into_iter()
        .filter_map(|e| Version::leer(&e.version).ok().map(|v| (v, e.carpeta)))
        .max_by_key(|(v, _)| *v);
    let Some((v, carpeta)) = mas_alta else {
        return Situacion {
            estado: Estado::Ausente,
            carpeta: None,
        };
    };
    Situacion {
        estado: estado_de(v, propia),
        carpeta: Some(carpeta),
    }
}

/// Estado que tendría una extensión de la versión `v` frente al ejecutable `propia`. Es la misma
/// regla para la que ya está en un editor y para la de una VSIX antes de instalarla (una VSIX
/// [`Estado::Obsoleta`] no se instala nunca).
pub fn estado_de(v: Version, propia: Version) -> Estado {
    if v < PRIMERA_COMPATIBLE {
        Estado::Obsoleta(v)
    } else if v < propia {
        Estado::Anterior(v)
    } else if v == propia {
        Estado::AlDia
    } else {
        Estado::Posterior(v)
    }
}

/// Solo el estado de [`situacion_en`].
pub fn estado_en(extensiones: &Path, propia: Version) -> Estado {
    situacion_en(extensiones, propia).estado
}

/// ¿Hay alguna extensión de Engram (de cualquier versión) en la carpeta `extensions` de un editor?
pub fn esta_instalada(extensiones: &Path) -> bool {
    estado_en(extensiones, Version::nueva(0, 0, 0)) != Estado::Ausente
}

#[cfg(test)]
mod pruebas {
    use super::*;

    const PROPIA: Version = Version::nueva(5, 0, 1);

    /// Carpeta `extensions` falsa con las carpetas de extensión dadas: nunca el `~` real.
    fn estado(nombre: &str, carpetas: &[&str]) -> Estado {
        let base =
            std::env::temp_dir().join(format!("engram-estext-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        for c in carpetas {
            std::fs::create_dir_all(base.join(c)).unwrap();
        }
        let e = estado_en(&base, PROPIA);
        let _ = std::fs::remove_dir_all(&base);
        e
    }

    #[test]
    fn los_cinco_estados() {
        assert_eq!(estado("vacio", &[]), Estado::Ausente);
        assert_eq!(
            estado("vieja", &["sugo-labs.sugo-engram-0.9.1"]),
            Estado::Obsoleta(Version::nueva(0, 9, 1))
        );
        assert_eq!(
            estado("anterior", &["sugo-labs.sugo-engram-5.0.0-win32-x64"]),
            Estado::Anterior(Version::nueva(5, 0, 0))
        );
        assert_eq!(
            estado("aldia", &["sugo-labs.sugo-engram-5.0.1"]),
            Estado::AlDia
        );
        assert_eq!(
            estado("nueva", &["sugo-labs.sugo-engram-5.1.0"]),
            Estado::Posterior(Version::nueva(5, 1, 0))
        );
    }

    /// Convivencia tras actualizar: manda la más alta (sin distinguir mayúsculas), aunque la vieja
    /// siga en disco.
    #[test]
    fn manda_la_version_mas_alta_de_la_carpeta() {
        assert_eq!(
            estado(
                "conviven",
                &["sugo-labs.sugo-engram-0.9.1", "SUGO-Labs.SUGO-Engram-5.0.1"]
            ),
            Estado::AlDia
        );
    }

    #[test]
    fn nombres_raros_o_sin_version_se_ignoran() {
        assert_eq!(
            estado(
                "raros",
                &[
                    "sugo-labs.sugo-engram-",
                    "sugo-labs.sugo-engram-extra",
                    "sugo-labs.sugo-engram-01.2.3",
                    "sugo-labs.sugo-engram-1.2",
                    "otra.cosa-0.1.0",
                ]
            ),
            Estado::Ausente
        );
    }

    #[test]
    fn solo_al_dia_y_posterior_no_piden_instalar() {
        assert!(Estado::Ausente.necesita_instalar());
        assert!(Estado::Obsoleta(Version::nueva(0, 9, 1)).necesita_instalar());
        assert!(Estado::Anterior(Version::nueva(5, 0, 0)).necesita_instalar());
        assert!(!Estado::AlDia.necesita_instalar());
        assert!(!Estado::Posterior(Version::nueva(9, 0, 0)).necesita_instalar());
    }
}
