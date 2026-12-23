//! Lo que `health` mira FUERA del almacén, inyectable: configuración, raíz de la instalación,
//! directorio personal y de trabajo, identidad del corpus y el ejecutable instalado.
//!
//! Por qué un objeto: `src/health.js` leía `process.env`, `homedir()`, `process.cwd()`,
//! `PROJECT_ROOT` y lanzaba `engram --version` desde dentro de cada comprobación. Aquí todo entra
//! por un campo, así que la prueba diferencial (y la orden `engram verificar`) arma un
//! mundo con hogares y carpetas temporales sin tocar el `~/.claude` real ni lanzar procesos.
//!
//! Puerta pública (del módulo padre): [`Mundo`], [`LectorDeVersion`], [`LectorDeTraslado`],
//! [`Traslado`].

use super::arranque::LectorDeArranque;
use super::medicion::LectorDeMedicion;
use super::privacidad::LectorDePermisos;
use crate::actualizador::intercambio::version_del_ejecutable;
use crate::actualizador::version::Version;
use crate::config::Config;
use crate::espejo_preferencias::corpus_del_proceso;
use crate::instalador::entorno::nombre_ejecutable;
use crate::rutas::disco_windows::en_disco_de_windows;
use crate::rutas::{directorio_personal, Rutas};
use crate::tuberia::Plataforma;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Versión que declara un ejecutable (`versionDelEjecutable`), o `None` si no responde bien.
pub type LectorDeVersion = Arc<dyn Fn(&Path) -> Option<String> + Send + Sync>;

/// Lo que el sello del traslado dice de la instalación (ver [`LectorDeTraslado`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Traslado {
    /// Sin sello: la instalación no viene de un traslado desde la 4.x (o es anterior al sello).
    SinSello,
    /// Trasladada desde la 4.x de `raiz_origen`, cuya base es `base_origen`.
    Sellado {
        /// Raíz de la 4.x de origen.
        raiz_origen: PathBuf,
        /// Su base de datos.
        base_origen: PathBuf,
        /// Cuántas memorias de esa base no están en la de esta instalación (creadas desde el
        /// traslado); `Ok(None)` si la base de origen ya no existe, `Err` si no se pudo contar.
        faltan: Result<Option<u64>, String>,
        /// El origen está como al sellar (solo `stat`): nadie ha guardado en él desde el traslado y
        /// no se ha contado (`faltan` es entonces 0).
        sin_cambios: bool,
    },
    /// Hay sello pero no se puede leer (el motivo).
    Ilegible(String),
}

/// Quien lee el sello del traslado de la raíz dada y cuenta lo que falta. Costura: en producción es
/// el sello del relevo ([`crate::relevo::sello`]) sobre la base del mundo y las pruebas inyectan el
/// que quieran, sin bases reales.
pub type LectorDeTraslado = Arc<dyn Fn(&Path) -> Traslado + Send + Sync>;

/// El mundo de `health`.
#[derive(Clone)]
pub struct Mundo {
    /// Variables de entorno ya leídas (`env` de `runHealthCheck`).
    pub config: Config,
    /// Raíz de la instalación (`PROJECT_ROOT`): genoma, anclajes, modelos, canario por defecto.
    pub raiz: PathBuf,
    /// Directorio personal (`homedir()`); sin él no hay configuración global de clientes.
    pub hogar: Option<PathBuf>,
    /// Directorio de trabajo (`process.cwd()`): la configuración de cliente del proyecto.
    pub cwd: PathBuf,
    /// Identidad del corpus abierto (`idCorpus(db.name)`): dueño esperado del espejo.
    pub corpus: Option<String>,
    /// Ejecutable instalado (`rutaInstalada()`), exista o no.
    pub ejecutable: PathBuf,
    /// Versión que debe tener el ejecutable instalado: la del ejecutable que corre (D-723). `None`
    /// solo en pruebas que no la fijan.
    pub version_esperada: Option<String>,
    /// Quien interroga al ejecutable.
    pub version_de: LectorDeVersion,
    /// ¿Audita `health` la extensión de VS Code de cada editor en uso? Sí en el producto; el
    /// oráculo de Node no tiene esa comprobación y la diferencial la apaga para comparar el resto.
    pub revisa_extension_de_editor: bool,
    /// Carpetas de proyecto que se miran además de `cwd` al buscar clientes que siguen en la 4.x
    /// (la verificación del instalador pasa la carpeta desde la que se lanzó).
    pub proyectos_extra: Vec<PathBuf>,
    /// ¿Mira `health` lo que queda de la 4.x tras un traslado (clientes que la siguen arrancando y
    /// memorias guardadas allí después)? Sí en el producto; el oráculo de Node no lo tiene y la
    /// diferencial lo apaga para comparar el resto.
    pub revisa_traslado: bool,
    /// Quien lee el sello del traslado.
    pub traslado: LectorDeTraslado,
    /// Quien mira el arranque automático del demonio (solo Windows): si falta el programa que
    /// ejecuta su lanzador. El oráculo de Node no tiene esta comprobación y la diferencial inyecta
    /// «sin problema».
    pub arranque: LectorDeArranque,
    /// Quien pregunta al demonio cuántos turnos dejó sin medir. Sin dato por defecto: solo la orden
    /// `engram verificar` lo enchufa.
    pub medicion: LectorDeMedicion,
    /// Quien mira si otras cuentas del equipo pueden entrar en la carpeta. El oráculo de Node no
    /// tiene esta comprobación y la diferencial inyecta «nada que decir».
    pub permisos: LectorDePermisos,
    /// La base, si está en un disco de Windows y esto corre en Linux.
    pub base_en_disco_de_windows: Option<PathBuf>,
}

impl fmt::Debug for Mundo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mundo")
            .field("raiz", &self.raiz)
            .field("hogar", &self.hogar)
            .field("cwd", &self.cwd)
            .field("corpus", &self.corpus)
            .field("ejecutable", &self.ejecutable)
            .field("version_esperada", &self.version_esperada)
            .finish_non_exhaustive()
    }
}

impl Mundo {
    /// El mundo del proceso en marcha sobre la base de `ruta_bd`.
    ///
    /// Sin usuario legible no hay identidad de corpus (`corpus` vacío: cualquier espejo con dueño
    /// cuenta como ajeno); sin carpeta de trabajo legible se usa `.`. Ninguna de las dos impide
    /// el diagnóstico: `health` no falla, informa.
    pub fn del_proceso(config: Config, raiz: PathBuf, ruta_bd: &Path) -> Mundo {
        Mundo {
            hogar: directorio_personal(&config).map(PathBuf::from),
            cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            corpus: corpus_del_proceso(ruta_bd).ok().flatten(),
            ejecutable: raiz
                .join("bin")
                .join(nombre_ejecutable(Plataforma::actual())),
            // La versión del producto es la del ejecutable que corre (D-723): `health` compara
            // con ella la del `bin/engram` instalado.
            version_esperada: Some(Version::texto_del_ejecutable().to_string()),
            version_de: Arc::new(version_del_ejecutable),
            revisa_extension_de_editor: true,
            proyectos_extra: Vec::new(),
            revisa_traslado: true,
            traslado: {
                let base = ruta_bd.to_path_buf();
                Arc::new(move |raiz: &Path| super::origen_trasladado::leer(raiz, &base))
            },
            arranque: {
                let raiz = raiz.clone();
                super::arranque::lector_del_proceso(
                    &config,
                    Arc::new(move || super::arranque::del_sistema(&raiz)),
                )
            },
            medicion: Arc::new(|| None),
            permisos: super::privacidad::lector_del_proceso(&raiz, ruta_bd),
            base_en_disco_de_windows: en_disco_de_windows(ruta_bd).then(|| ruta_bd.to_path_buf()),
            config,
            raiz,
        }
    }

    /// Mundo mínimo para pruebas de UNA comprobación: raíz y hogar vacíos dentro de `base`, sin
    /// traslado, sin editores y con un arranque sin problema. La prueba cambia el campo que ejerce.
    #[cfg(test)]
    pub(super) fn de_prueba(base: &Path) -> Mundo {
        Mundo {
            config: Config::desde_pares(Vec::<(String, String)>::new()),
            raiz: base.join("raiz"),
            hogar: Some(base.join("home")),
            cwd: base.join("ws"),
            corpus: None,
            ejecutable: base.join("raiz").join("bin").join("engram"),
            version_esperada: None,
            version_de: Arc::new(|_| None),
            revisa_extension_de_editor: false,
            proyectos_extra: Vec::new(),
            revisa_traslado: false,
            traslado: Arc::new(|_| Traslado::SinSello),
            arranque: Arc::new(|| super::arranque::Arranque::SinProblema),
            medicion: Arc::new(|| None),
            permisos: Arc::new(Vec::new),
            base_en_disco_de_windows: None,
        }
    }

    /// Las rutas de la instalación (dueño del canario y del modelo por defecto).
    pub(super) fn rutas(&self) -> Rutas {
        Rutas::desde_raiz(&self.raiz)
    }
}
