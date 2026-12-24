//! Qué demonio lanza una instalación: la ÚNICA regla, con un solo dueño. La usan el auto-arranque
//! del cliente (`tuberia::cliente`) y quien distingue el demonio de otra instalación
//! (`servicio::mando`); ninguno decide
//! por su cuenta, así que no pueden discrepar.
//!
//! Regla: el demonio de una raíz es SIEMPRE el ejecutable de Rust de su `bin/`
//! (`<raíz>/bin/engram[.exe] demonio`), sea una instalación 5.0 o un clon de desarrollo. No hay
//! variable de entorno ni forma de la raíz que elija otro: el demonio de Node salió del producto
//! con la 5.0. Un clon que quiera auto-arranque necesita su `bin/engram` (lo deja `engram instalar`
//! o una copia del compilado); sin él, el lanzamiento falla con un error claro y el cliente cae a
//! su modo degradado, nunca a otro programa elegido a ciegas.
//!
//! Por qué no «el ejecutable en curso» en el clon: quien conecta puede ser un binario de pruebas,
//! y relanzarlo con `demonio` ejecutaría como demonio las pruebas cuyo nombre lo contiene.
//!
//! Puerta pública: [`Demonio`], [`SUBORDEN_DEMONIO`], [`Demonio::de_la_raiz`].

use crate::instalador::entorno::nombre_ejecutable;
use crate::tuberia::Plataforma;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Nombre del subcomando del ejecutable que arranca el demonio de Rust.
pub const SUBORDEN_DEMONIO: &str = "demonio";

/// El demonio que corresponde a una raíz de instalación: su ejecutable con [`SUBORDEN_DEMONIO`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Demonio {
    /// `<raíz>/bin/engram[.exe]`.
    pub ejecutable: PathBuf,
}

impl Demonio {
    /// El demonio de `raiz` (ver la cabecera del módulo). No lee el disco: no comprueba que el
    /// ejecutable exista, de eso se ocupa quien lo lanza (un fallo claro de «no se pudo lanzar» y
    /// no una elección silenciosa de otro programa).
    pub fn de_la_raiz(raiz: &Path) -> Self {
        Self {
            ejecutable: raiz
                .join("bin")
                .join(nombre_ejecutable(Plataforma::actual())),
        }
    }

    /// Programa y argumentos que lanzan este demonio.
    pub fn orden(&self) -> (OsString, Vec<OsString>) {
        (
            self.ejecutable.clone().into_os_string(),
            vec![OsString::from(SUBORDEN_DEMONIO)],
        )
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::rutas::instalacion;

    fn carpeta(nombre: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("engram-demonio-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// La regla no mira la forma de la raíz: clon (con o sin marcador), instalación y carpeta
    /// vacía lanzan el ejecutable de su `bin/`, con `.exe` solo en Windows.
    #[test]
    fn toda_raiz_lanza_el_ejecutable_de_su_bin() {
        let exe = if cfg!(windows) {
            "engram.exe"
        } else {
            "engram"
        };
        let repo = carpeta("repo");
        std::fs::write(
            repo.join("package.json"),
            format!("{{\"name\":\"{}\"}}", crate::rutas::NOMBRE_PAQUETE),
        )
        .unwrap();
        let instalada = carpeta("instalada");
        instalacion::marcar(&instalada).unwrap();
        let nada = carpeta("nada");
        for raiz in [&repo, &instalada, &nada] {
            assert_eq!(
                Demonio::de_la_raiz(raiz),
                Demonio {
                    ejecutable: raiz.join("bin").join(exe)
                }
            );
        }
        instalacion::marcar(&repo).unwrap();
        assert_eq!(
            Demonio::de_la_raiz(&repo).ejecutable,
            repo.join("bin").join(exe)
        );
        for d in [repo, instalada, nada] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn la_orden_es_su_ejecutable_con_la_suborden() {
        let demonio = Demonio {
            ejecutable: PathBuf::from("/r/bin/engram"),
        };
        let (programa, args) = demonio.orden();
        assert_eq!(programa, OsString::from("/r/bin/engram"));
        assert_eq!(args, vec![OsString::from("demonio")]);
    }
}
