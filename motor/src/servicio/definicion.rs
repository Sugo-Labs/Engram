//! Qué es un servicio: el nombre es fijo, y lo que varía es la orden que lanza el supervisor y las
//! rutas de las que cuelgan sus artefactos. Porte de los datos comunes de `ServicioBase`
//! (`src/daemon/servicio/base.js`).
//!
//! La ORDEN es un parámetro y no una constante: qué demonio lanza una instalación lo decide
//! `rutas::demonio::Demonio` y `entorno::orden_del_producto` lo traduce a
//! [`OrdenLanzada::demonio_de_rust`]; los artefactos aceptan cualquier orden (las pruebas
//! diferenciales siguen comparando con Node la forma de su `node <raíz>/bin/engramd.js`).
//!
//! Puerta pública: [`OrdenLanzada`], [`Definicion`], [`unir`].

use std::path::Path;

use crate::instalador::orden_en_path::orden_del_proceso;
use crate::rutas::demonio::SUBORDEN_DEMONIO;
use crate::tuberia::{ContextoRutas, Plataforma};

/// Programa y argumentos que el supervisor del sistema lanza.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrdenLanzada {
    programa: String,
    argumentos: Vec<String>,
}

impl OrdenLanzada {
    /// Una orden cualquiera: `programa` con sus `argumentos`.
    pub fn nueva(programa: impl Into<String>, argumentos: Vec<String>) -> Self {
        Self {
            programa: programa.into(),
            argumentos,
        }
    }

    /// El demonio de Rust: `<ruta_engram> demonio`. La ruta debe ser absoluta: el supervisor no
    /// hereda el PATH de la sesión.
    pub fn demonio_de_rust(ruta_engram: &str) -> Self {
        Self::nueva(ruta_engram, vec![SUBORDEN_DEMONIO.to_string()])
    }

    /// El programa y luego sus argumentos, en el orden en que se lanzan. Cada artefacto los
    /// entrecomilla o los separa a su manera (VBS, unidad de systemd, plist).
    pub fn elementos(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.programa.as_str()).chain(self.argumentos.iter().map(String::as_str))
    }
}

/// Todo lo que los artefactos necesitan saber, ya resuelto: nada lee el entorno ni el disco al
/// calcularlos (por eso se prueban en cualquier sistema sin tocar nada).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definicion {
    /// Raíz de instalación: directorio de trabajo del servicio (`projectRoot`).
    pub raiz: String,
    /// Qué lanza el supervisor.
    pub orden: OrdenLanzada,
    /// Directorio personal del usuario (de él cuelgan la unidad de systemd y el plist). `None`
    /// en Windows, que no lo usa.
    pub home: Option<String>,
    /// `XDG_CONFIG_HOME` si está definida y no vacía (`env.XDG_CONFIG_HOME || ...` de Node).
    pub xdg_config: Option<String>,
    /// Registro propio del demonio (`daemon.log`), el que ficha `status`.
    pub log_demonio: String,
}

impl Definicion {
    /// Registro del propio supervisor: `<raíz>/data/daemon-service.log`. SEPARADO de
    /// `daemon.log` a propósito: la redirección que hace el supervisor del stderr del proceso no
    /// debe pelear con el append y la rotación internos del demonio.
    pub fn log_servicio(&self) -> String {
        unir(&self.raiz, &["data", "daemon-service.log"])
    }

    /// Cómo se teclea `engram <resto>` para esta instalación, para los mensajes que lo piden
    /// (`instalador::orden_en_path`). No confundir con [`Definicion::orden`], la que lanza el
    /// supervisor.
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

/// `path.join` de Node con las reglas del sistema en el que se corre: junta, quita `.` y `..` y
/// colapsa separadores, pero NO convierte en absoluta una ruta relativa.
///
/// Por qué no `PathBuf::join`: sobre `C:/Users/x` (un `HOME` con barras, habitual desde Git Bash)
/// deja separadores mezclados, y Node los normaliza a `\`; los artefactos se comparan byte a byte
/// con los de Node. Con un `cwd` vacío, `resolver` de [`ContextoRutas`] no antepone nada.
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

    #[test]
    fn la_orden_del_demonio_es_el_ejecutable_con_la_suborden() {
        let r = OrdenLanzada::demonio_de_rust("/opt/engram/bin/engram");
        assert_eq!(
            r.elementos().collect::<Vec<_>>(),
            ["/opt/engram/bin/engram", "demonio"]
        );
    }
}
