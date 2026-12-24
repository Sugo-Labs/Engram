//! Todo lo que el instalador necesita saber del mundo, inyectable.
//!
//! Por qué un solo objeto: el instalador de Node leía `process.env`, `os.homedir()`,
//! `process.cwd()`, `Date` y lanzaba `claude --version` repartido por todo el fichero, así que sus
//! pruebas tenían que manipular el entorno GLOBAL del proceso. Aquí cada dependencia del exterior
//! entra por un campo: las pruebas (y el arnés diferencial contra Node) construyen un [`Entorno`]
//! con un directorio personal y un espacio de trabajo temporales, un reloj fijo y un
//! `claude --version` de mentira, y NADA toca la configuración real de ningún cliente.
//!
//! Puerta pública: [`Entorno`], [`Reloj`].

use super::error::ErrorInstalador;
use super::extension_editor::MundoEditores;
use super::nombre_corto::{self, NombreCorto};
use super::orden_en_path::MundoPath;
use crate::actualizador::Version;
use crate::compat_js::ahora_ms;
use crate::config::Config;
use crate::inferencia::dispositivo::Sondeo;
use crate::inferencia::gpu::sondear;
use crate::rutas::{clave_directorio_personal, directorio_personal_de};
use crate::tuberia::Plataforma;
use std::cell::Cell;
use std::collections::HashMap;

/// Fuente de la hora, en milisegundos desde la época (`Date.now()`).
#[derive(Debug, Clone)]
pub enum Reloj {
    /// El reloj del sistema.
    Sistema,
    /// Avanza `paso` ms en cada lectura a partir de `inicio`: instantes distintos y reproducibles
    /// (los nombres de las copias de seguridad ordenan por su marca de tiempo).
    Escalonado {
        /// Siguiente valor a devolver.
        actual: Cell<i64>,
        /// Incremento por lectura.
        paso: i64,
    },
}

impl Reloj {
    /// Reloj escalonado que empieza en `inicio_ms`.
    pub fn escalonado(inicio_ms: i64, paso_ms: i64) -> Self {
        Self::Escalonado {
            actual: Cell::new(inicio_ms),
            paso: paso_ms,
        }
    }

    /// La hora actual en ms.
    pub fn ahora(&self) -> i64 {
        match self {
            Self::Sistema => ahora_ms(),
            Self::Escalonado { actual, paso } => {
                let v = actual.get();
                // Saturar: un paso o inicio absurdo no debe desbordar (pánico en depuración).
                actual.set(v.saturating_add(*paso));
                v
            }
        }
    }
}

/// Ejecutor de la orden `claude <args>`: su salida estándar si termina bien y `None` si no
/// (`claude` ausente del PATH, código distinto de 0, tope vencido). No lleva la causa a propósito:
/// el texto de error de `cmd` sale en el idioma de Windows y haría la salida del instalador
/// dependiente de la máquina; quien falla manda al usuario a ejecutar la orden él. Es la ÚNICA costura por la
/// que el instalador habla con el programa externo de Claude Code (versión y registro del MCP),
/// para probarlo sin un `claude` real.
pub type EjecutorClaude = Box<dyn Fn(&[&str]) -> Option<String>>;

/// Sondeo de la gráfica NVIDIA. Es la ÚNICA costura por la que el instalador mira la máquina para
/// decidir la GPU: en producción es el sondeo del motor (`inferencia::gpu::sondear`, que no crea
/// contexto y vuelca sus fallos en `Sondeo::error`, así que nunca rompe una instalación) y las
/// pruebas inyectan el sondeo que quieran sin depender de la máquina.
pub type SondaGpu = Box<dyn Fn() -> Sondeo>;

/// El mundo exterior del instalador.
pub struct Entorno {
    /// Reglas de rutas y de enlaces (junction/symlink) a aplicar.
    pub plataforma: Plataforma,
    /// Directorio personal del usuario (`os.homedir()`).
    pub home: String,
    /// Directorio de trabajo del proceso (`process.cwd()`).
    pub cwd: String,
    /// Directorio desde el que el usuario lanzó la instalación. Coincide con `cwd` salvo en el
    /// relevo de la primera instalación, que corre con `cwd` en la carpeta de datos y por eso ya
    /// no ve las señales de cliente (`.vscode/hooks.json`, `.cursor`) del proyecto del usuario.
    /// Solo la detección de cliente lo lee; lo que se ESCRIBE sigue yendo a `cwd`.
    pub cwd_origen: String,
    /// Raíz de la instalación (`PROJECT_ROOT`).
    pub raiz: String,
    /// Variables de entorno del proceso (`process.env`).
    pub variables: HashMap<String, String>,
    /// Fuente de la hora.
    pub reloj: Reloj,
    /// Lanza `claude <args>` (inyectable: ver [`EjecutorClaude`]).
    pub ejecutor_claude: EjecutorClaude,
    /// Sondea la gráfica (inyectable: ver [`SondaGpu`]).
    pub sonda_gpu: SondaGpu,
    /// Nombre corto 8.3 de una ruta (inyectable: ver [`NombreCorto`]).
    pub nombre_corto: NombreCorto,
    /// Descarga de la VSIX y órdenes de los editores (inyectable: ver [`MundoEditores`]).
    pub editores: MundoEditores,
    /// El PATH del usuario de Windows (inyectable: ver [`MundoPath`]); en Unix no se usa.
    pub path_usuario: MundoPath,
    /// Ruta de ESTE ejecutable (`current_exe`): el instalador es el ejecutable.
    pub exe_actual: String,
    /// Versión de este ejecutable (la que imprime `engram --version`).
    pub version: String,
}

impl Entorno {
    /// Valor de la variable de entorno `nombre`. En Windows no distingue mayúsculas, como
    /// `process.env`.
    pub fn variable(&self, nombre: &str) -> Option<&str> {
        if let Some(v) = self.variables.get(nombre) {
            return Some(v);
        }
        if self.plataforma == Plataforma::Windows {
            return self
                .variables
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(nombre))
                .map(|(_, v)| v.as_str());
        }
        None
    }

    /// Une partes de ruta con las reglas de la plataforma del entorno.
    pub fn unir(&self, partes: &[&str]) -> String {
        super::estilo_ruta::unir(self.plataforma, partes)
    }

    /// Declara el directorio de origen que traspasó el relevo; `None` (instalación normal) deja
    /// `cwd_origen` igual a `cwd`.
    pub fn con_origen(mut self, origen: Option<String>) -> Self {
        if let Some(o) = origen {
            self.cwd_origen = o;
        }
        self
    }

    /// Carpeta `bin/` de la instalación.
    pub fn bin(&self) -> String {
        self.unir(&[&self.raiz, "bin"])
    }

    /// Nombre del ejecutable según la plataforma.
    pub fn nombre_ejecutable(&self) -> &'static str {
        nombre_ejecutable(self.plataforma)
    }

    /// Ruta del ejecutable INSTALADO: `<raíz>/bin/engram[.exe]`.
    pub fn ejecutable_instalado(&self) -> String {
        self.unir(&[&self.raiz, "bin", self.nombre_ejecutable()])
    }

    /// Base de los entornos de prueba: cada prueba dice solo lo suyo con
    /// `..Entorno::de_prueba()`. Nada de lo que trae toca el equipo real: las carpetas cuelgan de una
    /// temporal que no se crea y ningún mundo exterior es el de producción.
    #[cfg(test)]
    pub(crate) fn de_prueba() -> Self {
        let nada = std::env::temp_dir()
            .join("engram-entorno-de-prueba")
            .to_string_lossy()
            .into_owned();
        Self {
            plataforma: Plataforma::actual(),
            home: nada.clone(),
            cwd: nada.clone(),
            cwd_origen: nada.clone(),
            raiz: nada,
            variables: HashMap::new(),
            reloj: Reloj::Sistema,
            ejecutor_claude: Box::new(|_| None),
            sonda_gpu: Box::new(Sondeo::default),
            nombre_corto: Box::new(|_| None),
            editores: MundoEditores::de_prueba(),
            path_usuario: MundoPath::de_prueba(),
            exe_actual: String::new(),
            version: "0.0.0".into(),
        }
    }

    /// Entorno del proceso en marcha. `raiz` es la raíz de la instalación ya resuelta por quien
    /// llama (la deducción por marcador vive en [`crate::rutas`]).
    ///
    /// # Errors
    ///
    /// [`ErrorInstalador::Entorno`] si no se puede determinar el directorio personal;
    /// [`ErrorInstalador`] de E/S si no se puede leer el directorio actual o la ruta de este
    /// ejecutable.
    pub fn del_proceso(
        raiz: String,
        ejecutor_claude: EjecutorClaude,
    ) -> Result<Self, ErrorInstalador> {
        let plataforma = Plataforma::actual();
        let variables: HashMap<String, String> = std::env::vars_os()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.to_string_lossy().into_owned(),
                )
            })
            .collect();
        // El dueño del directorio personal es `rutas` (clave por plataforma y coincidencia sin
        // mayúsculas en Windows): el instalador le pasa su mapa en vez de repetir la regla.
        let home = directorio_personal_de(plataforma, &Config::desde_pares(variables.clone()))
            .ok_or_else(|| {
                ErrorInstalador::Entorno(format!(
                    "No se puede determinar el directorio personal (falta la variable {}).",
                    clave_directorio_personal(plataforma)
                ))
            })?;
        let cwd = std::env::current_dir()
            .map_err(|e| ErrorInstalador::io(".", e))?
            .to_string_lossy()
            .into_owned();
        let path_usuario = MundoPath::real(&home);
        let exe_actual = std::env::current_exe()
            .map_err(|e| ErrorInstalador::io("<ejecutable>", e))?
            .to_string_lossy()
            .into_owned();
        Ok(Self {
            plataforma,
            home,
            cwd_origen: cwd.clone(),
            cwd,
            raiz,
            variables,
            reloj: Reloj::Sistema,
            ejecutor_claude,
            sonda_gpu: Box::new(sondear),
            nombre_corto: nombre_corto::del_sistema(),
            editores: MundoEditores::real(),
            path_usuario,
            exe_actual,
            version: Version::texto_del_ejecutable().to_string(),
        })
    }
}

/// Nombre del fichero ejecutable según la plataforma: `engram.exe` en Windows, `engram` en el resto.
pub fn nombre_ejecutable(plataforma: Plataforma) -> &'static str {
    if plataforma == Plataforma::Windows {
        "engram.exe"
    } else {
        "engram"
    }
}

/// Veracidad de JavaScript de una variable de entorno (`process.env.X` truthy): una cadena es
/// verdadera salvo que sea vacía, así que `"0"` o `"false"` SÍ cuentan como verdaderas.
pub fn variable_verdadera(entorno: &Entorno, nombre: &str) -> bool {
    entorno.variable(nombre).is_some_and(|v| !v.is_empty())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn entorno(plataforma: Plataforma, vars: &[(&str, &str)]) -> Entorno {
        Entorno {
            plataforma,
            home: "/h".into(),
            cwd: "/w".into(),
            cwd_origen: "/w".into(),
            raiz: "/r".into(),
            variables: vars
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            reloj: Reloj::escalonado(1000, 5),
            exe_actual: "/r/bin/engram".into(),
            version: "1.0.0".into(),
            ..Entorno::de_prueba()
        }
    }

    #[test]
    fn variables_segun_plataforma() {
        let w = entorno(Plataforma::Windows, &[("Path", "x")]);
        assert_eq!(w.variable("PATH"), Some("x"));
        let p = entorno(Plataforma::Posix, &[("Path", "x")]);
        assert_eq!(p.variable("PATH"), None);
        assert!(!variable_verdadera(&p, "Path_no"));
        assert!(variable_verdadera(&p, "Path"));
    }

    #[test]
    fn variable_vacia_no_es_verdadera() {
        let e = entorno(Plataforma::Posix, &[("A", "")]);
        assert!(!variable_verdadera(&e, "A"));
    }

    #[test]
    fn reloj_escalonado_avanza() {
        let r = Reloj::escalonado(10, 3);
        assert_eq!((r.ahora(), r.ahora(), r.ahora()), (10, 13, 16));
    }

    #[test]
    fn el_origen_por_defecto_es_el_cwd_y_el_relevo_lo_cambia() {
        let e = entorno(Plataforma::Posix, &[]);
        assert_eq!(e.cwd_origen, "/w");
        let e = e.con_origen(None);
        assert_eq!(e.cwd_origen, "/w");
        let e = e.con_origen(Some("/u".into()));
        assert_eq!((e.cwd.as_str(), e.cwd_origen.as_str()), ("/w", "/u"));
    }

    #[test]
    fn rutas_derivadas_de_la_raiz() {
        let e = entorno(Plataforma::Posix, &[]);
        assert_eq!(e.bin(), "/r/bin");
        assert_eq!(e.ejecutable_instalado(), "/r/bin/engram");
    }
}
