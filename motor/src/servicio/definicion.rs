//! Lo que hace falta saber de una instalación para mirar su entrada de arranque: la raíz, las
//! carpetas de las que cuelgan la unidad y el plist, y el registro de su demonio.
//!
//! Puerta pública: [`Definicion`], [`unir`].

use std::path::Path;

use crate::instalador::orden_en_path::orden_del_proceso;
use crate::tuberia::{ContextoRutas, Plataforma};

/// Todo ya resuelto: nada lee el entorno ni el disco al componer las rutas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definicion {
    /// Raíz de instalación: la que una entrada propia cita.
    pub raiz: String,
    /// Directorio personal del usuario (de él cuelgan la unidad de systemd y el plist). `None`
    /// en Windows, que no lo usa.
    pub home: Option<String>,
    /// `XDG_CONFIG_HOME` si está definida y no vacía.
    pub xdg_config: Option<String>,
    /// Registro propio del demonio (`daemon.log`), el que ficha `status`.
    pub log_demonio: String,
}

impl Definicion {
    /// Cómo se teclea `engram <resto>` para esta instalación, para los mensajes que lo piden
    /// (`instalador::orden_en_path`).
    pub(crate) fn orden_de_engram(&self, resto: &str) -> String {
        orden_del_proceso(Path::new(&self.raiz), resto)
    }

    /// La raíz de OTRA instalación si `citada` (la que dice una entrada de arranque ya registrada)
    /// no es la de esta definición; `None` si es la misma. Único dueño de esa comparación para
    /// systemd y launchd (barras y barra final no cuentan; las mayúsculas, solo en Windows).
    pub fn raiz_ajena(&self, citada: &str) -> Option<String> {
        let clave = |r: &str| {
            let normal = r.trim().replace('\\', "/");
            let normal = normal.trim_end_matches('/');
            if cfg!(windows) {
                normal.to_lowercase()
            } else {
                normal.to_string()
            }
        };
        (clave(citada) != clave(&self.raiz)).then(|| citada.trim().to_string())
    }
}

/// Junta `base` y `partes` con las reglas del sistema en el que se corre: quita `.` y `..` y
/// colapsa separadores, pero NO convierte en absoluta una ruta relativa.
///
/// Por qué no `PathBuf::join`: sobre `C:/Users/x` (un `HOME` con barras, habitual desde Git Bash)
/// deja separadores mezclados. Con un `cwd` vacío, `resolver` de [`ContextoRutas`] no antepone nada.
pub fn unir(base: &str, partes: &[&str]) -> String {
    let sep = if Plataforma::actual() == Plataforma::Windows {
        '\\'
    } else {
        '/'
    };
    let mut ruta = base.to_string();
    for p in partes {
        ruta.push(sep);
        ruta.push_str(p);
    }
    ContextoRutas::nuevo(Plataforma::actual(), "").resolver(&ruta)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn unir_normaliza_como_path_join() {
        if cfg!(windows) {
            assert_eq!(
                unir("C:/Users/x/", &["data", "a.log"]),
                r"C:\Users\x\data\a.log"
            );
            assert_eq!(unir(r"C:\a\b\..\c", &["x"]), r"C:\a\c\x");
            assert_eq!(unir(r"rel\raiz", &["data"]), r"rel\raiz\data");
        } else {
            assert_eq!(
                unir("/home/x//y/", &["data", "a.log"]),
                "/home/x/y/data/a.log"
            );
            assert_eq!(unir("/a/b/../c", &["x"]), "/a/c/x");
            assert_eq!(unir("rel/raiz", &["data"]), "rel/raiz/data");
        }
    }
}
