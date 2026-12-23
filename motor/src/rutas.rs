//! Rutas conocidas del proyecto: porte de `src/paths.js` (`PROJECT_ROOT`,
//! `hookLogPath`) y de `resolveDbPath` (`src/db.js`).
//!
//! `resolveDbPath` vive aquí y no con la base de datos porque el cliente de la
//! tubería necesita saber DÓNDE está la BD (para derivar el endpoint del demonio)
//! sin abrirla ni arrastrar el almacén.
//!
//! Raíz de instalación (único dueño de la decisión). En Node sale de la ubicación del script
//! (`src/` está un nivel por debajo) y NO existe ninguna variable de entorno que la fuerce (la
//! `ENGRAM_ROOT` que escribe `bin/setup-vscode.js` es para otro proceso, Node no la lee), así
//! que aquí tampoco hay override. En Rust, en este orden:
//! 1. El ejecutable está en `<X>/bin/` y `<X>` lleva el marcador de instalación 5.0
//!    ([`instalacion`]): raíz `<X>`, sin repositorio ni `package.json`.
//! 2. Se sube desde el directorio del ejecutable hasta el primer `package.json` cuyo `"name"`
//!    sea el de Engram (clon de desarrollo: `target/<perfil>/engram` resuelve la raíz del clon).
//!    En la 5.0 ese `package.json` es solo el guardián que frena el `npm run upgrade` de una 4.22
//!    o anterior (D-725) y conserva el nombre a propósito para seguir marcando el clon.
//!
//! Sin ninguna de las dos, el error dice qué falta ([`ErrorRutas::RaizNoEncontrada`]).
//!
//! También es el dueño de las rutas del USUARIO que el motor escribe fuera de la instalación: el
//! directorio personal ([`directorio_personal`]) y el espejo de preferencias
//! ([`ruta_espejo_preferencias`]).
//!
//! Y de las rutas de los modelos (`Rutas::modelo_embebedor`, `Rutas::modelo_reranker`): un solo
//! sitio sabe dónde vive cada GGUF por defecto y qué variable lo mueve.
//!
//! Y, en [`ajena`], de las rutas que manda otro proceso; y, en [`identidad`], de la identidad de una ruta (misma carpeta, contención) para el relevo y el
//! instalador; y, en [`disco_windows`], de si una ruta está en un disco de Windows visto desde WSL.
//!
//! Puerta pública: [`Rutas`], [`VARIABLE_BD`], [`NOMBRE_PAQUETE`], [`paquete_json`], [`instalacion`], [`identidad`], [`ajena`], [`disco_windows`], [`BASENAME_ESPEJO`], [`MODELO_EMBEBEDOR`],
//! [`MODELO_RERANKER`], [`directorio_personal`], [`directorio_personal_de`], [`ruta_espejo_preferencias`].

use crate::compat_js::recortar_js;
use crate::config::Config;
use crate::error::ErrorRutas;
use crate::json;
use crate::tuberia::Plataforma;
use std::path::{Path, PathBuf};

pub mod ajena;
pub mod demonio;
pub mod disco_windows;
pub mod identidad;
pub mod instalacion;

/// Nombre del fichero del espejo de preferencias en `~/.claude/` (estable: lo referencia el
/// `@import` del `CLAUDE.md` global).
pub const BASENAME_ESPEJO: &str = "engram-preferences.md";

/// Directorio personal como lo da `os.homedir()` de Node en el caso normal: `USERPROFILE` en
/// Windows y `HOME` en el resto, no vacía. Divergencia asumida: si la variable falta, Node caería a
/// la base de usuarios del sistema y aquí no hay directorio.
pub fn directorio_personal(config: &Config) -> Option<String> {
    directorio_personal_de(Plataforma::actual(), config)
}

/// Nombre de la variable que guarda el directorio personal en `plataforma` (`USERPROFILE` o
/// `HOME`). Único dueño de la tabla: ámbito, instalador y carpetas por defecto se la piden en vez
/// de repetir el `match`.
pub fn clave_directorio_personal(plataforma: Plataforma) -> &'static str {
    match plataforma {
        Plataforma::Windows => "USERPROFILE",
        Plataforma::Posix => "HOME",
    }
}

/// [`directorio_personal`] para una plataforma dada: quien razona sobre otro sistema (la tabla de
/// carpetas por defecto de [`instalacion::carpeta_por_defecto`], probada para los tres) o sobre un
/// mapa de variables propio (instalador, ámbito) pide aquí el valor en vez de leer la clave por su
/// cuenta.
///
/// En Windows los nombres de variable no distinguen mayúsculas, así que si la clave exacta no está
/// (o está vacía) se acepta cualquier capitalización (`Userprofile`): un entorno heredado así no
/// debe dejar al instalador sin directorio personal. La coincidencia exacta manda sobre las demás.
pub fn directorio_personal_de(plataforma: Plataforma, config: &Config) -> Option<String> {
    let clave = clave_directorio_personal(plataforma);
    let exacta = config.definida(clave);
    let valor = match plataforma {
        Plataforma::Windows => exacta.or_else(|| {
            config
                .variables()
                .find(|(k, v)| !v.is_empty() && k.eq_ignore_ascii_case(clave))
                .map(|(_, v)| v)
        }),
        Plataforma::Posix => exacta,
    };
    valor.map(str::to_string)
}

/// `~/.claude/engram-preferences.md` (`PreferencesMirror.path()`). El directorio personal es
/// `ENGRAM_PREFS_MIRROR_HOME` si está definida (también vacía: el `??` de Node solo salta con
/// ausente) o [`directorio_personal`]; la variable existe para que pruebas y montajes raros no
/// escriban en el directorio real. `None` si no hay directorio personal.
pub fn ruta_espejo_preferencias(config: &Config) -> Option<PathBuf> {
    let home = match config.texto("ENGRAM_PREFS_MIRROR_HOME") {
        Some(h) => h.to_string(),
        None => directorio_personal(config)?,
    };
    Some(PathBuf::from(home).join(".claude").join(BASENAME_ESPEJO))
}

/// `<raíz>/data` para una raíz que aún no es una [`Rutas`] (la consola y el instalador llevan la
/// raíz suelta). Único dueño del literal `data`: [`Rutas::datos`] y todo el que tiene solo la raíz
/// se lo piden, para que renombrar la carpeta sea un cambio en un sitio.
pub fn datos_de(raiz: &Path) -> PathBuf {
    raiz.join("data")
}

/// `<datos>/tmp`: copias de la base que duran lo que la orden que las mide. Junto a los datos y no
/// en la carpeta temporal del sistema: llevan la memoria entera.
pub fn copias_de(datos: &Path) -> PathBuf {
    datos.join("tmp")
}

/// `"name"` del `package.json` que marca la raíz del clon de desarrollo de Engram (y de una
/// instalación de Node 4.x, que el relevo distingue por su versión).
pub const NOMBRE_PAQUETE: &str = "sugo-labs-engram";

/// Tope de lectura de un `package.json` (el propio y el de cada ancestro que se sondea): el real
/// mide unos 4 KiB; 64 KiB cubre su crecimiento y un ancestro ajeno enorme no se carga entero.
const TOPE_PACKAGE_JSON: u64 = 64 * 1024;

/// Rutas del proyecto derivadas de una raíz.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rutas {
    raiz: PathBuf,
}

/// El `package.json` de `dir`, leído con tope y analizado; `None` si falta, no es UTF-8 o no es
/// JSON. Único lector del fichero: el criterio de raíz del clon ([`Rutas::es_repositorio`]) y el
/// relevo de una instalación de Node 4.x (que lee de él su versión) se lo piden. El producto 5.0
/// no saca de aquí su versión: la suya es la del ejecutable (`Version::texto_del_ejecutable`).
pub fn paquete_json(dir: &Path) -> Option<json::Valor> {
    crate::lectura_acotada::leer_texto_estricto(dir.join("package.json"), TOPE_PACKAGE_JSON)
        .ok()
        .and_then(|t| json::leer(&t).ok())
}

/// Cierto si `dir/package.json` existe, es JSON válido y es el de Engram. Un
/// `package.json` ilegible o ajeno en un directorio intermedio NO aborta la
/// búsqueda: simplemente no es la raíz y se sigue subiendo.
fn es_raiz(dir: &Path) -> bool {
    paquete_json(dir)
        .is_some_and(|v| v.campo("name").and_then(json::Valor::como_texto) == Some(NOMBRE_PAQUETE))
}

impl Rutas {
    /// Rutas sobre una raíz ya conocida (pruebas y llamadores que la reciben de fuera).
    pub fn desde_raiz(raiz: impl Into<PathBuf>) -> Self {
        Self { raiz: raiz.into() }
    }

    /// Decide la raíz a partir de `inicio`, el directorio del ejecutable: primero la instalación
    /// 5.0 (`inicio` es una carpeta `bin` cuyo padre lleva el marcador), después el clon (primer
    /// ancestro con el `package.json` de Engram, `inicio` incluido).
    ///
    /// Solo vale el padre INMEDIATO de una carpeta llamada exactamente `bin` y con marcador: un
    /// ejecutable en `/usr/local/bin` o `~/.cargo/bin` no tiene marcador, así que nunca da raíz.
    ///
    /// # Errors
    /// [`ErrorRutas::RaizNoEncontrada`] si no se cumple ninguno de los dos criterios.
    pub fn desde_ubicacion(inicio: &Path) -> Result<Self, ErrorRutas> {
        if inicio.file_name().is_some_and(|n| n == "bin") {
            if let Some(padre) = inicio.parent().filter(|p| instalacion::es_raiz(p)) {
                return Ok(Self {
                    raiz: padre.to_path_buf(),
                });
            }
        }
        inicio
            .ancestors()
            .find(|d| es_raiz(d))
            .map(|d| Self {
                raiz: d.to_path_buf(),
            })
            .ok_or_else(|| ErrorRutas::RaizNoEncontrada {
                inicio: inicio.to_path_buf(),
            })
    }

    /// Busca la raíz subiendo desde el directorio del ejecutable en marcha.
    ///
    /// # Errors
    ///
    /// [`ErrorRutas`] si no se puede localizar el ejecutable o no se encuentra la raíz de
    /// instalación.
    pub fn detectar() -> Result<Self, ErrorRutas> {
        let exe = std::env::current_exe().map_err(|e| ErrorRutas::EjecutableDesconocido {
            detalle: e.to_string(),
        })?;
        let dir = exe
            .parent()
            .ok_or_else(|| ErrorRutas::EjecutableDesconocido {
                detalle: "el ejecutable no tiene directorio padre".to_string(),
            })?;
        Self::desde_ubicacion(dir)
    }

    /// El demonio que lanza esta raíz (el ejecutable de su `bin/`): la regla vive en
    /// [`demonio::Demonio`].
    pub fn demonio(&self) -> demonio::Demonio {
        demonio::Demonio::de_la_raiz(&self.raiz)
    }

    /// Raíz del repositorio (`PROJECT_ROOT`).
    pub fn raiz(&self) -> &Path {
        &self.raiz
    }

    /// ¿Es la raíz un clon de desarrollo (lleva el `package.json` de Engram)? Un clon recibe
    /// también el marcador de instalación al aplicar `instalar` (D-514), así que el marcador no
    /// basta para distinguirlo; el actualizador lo pregunta aquí para no sustituir nunca el
    /// ejecutable de un repositorio, que se actualiza con git.
    pub fn es_repositorio(&self) -> bool {
        es_raiz(&self.raiz)
    }

    /// `<raíz>/data`: la carpeta de datos de la instalación (base, modelos, diario y cerrojo del
    /// actualizador...). Un solo dueño del nombre: todas las rutas de datos salen de aquí.
    pub fn datos(&self) -> PathBuf {
        datos_de(&self.raiz)
    }

    /// Fichero del cerrojo de posesión de la base `ruta_bd`: hermano de la base (`<base>.engram-lock`)
    /// y calculado sobre su ruta CANÓNICA (enlaces resueltos, mayúsculas y nombres cortos reales),
    /// para que toda ruta que llegue al mismo fichero dé el mismo cerrojo. Si la base aún no existe
    /// se canoniza su carpeta; si ni eso se puede, se usa la ruta tal cual. Un solo dueño del nombre.
    pub fn cerrojo_de_base(ruta_bd: &Path) -> PathBuf {
        let canonica = ruta_bd.canonicalize().ok().or_else(|| {
            let nombre = ruta_bd.file_name()?;
            Some(ruta_bd.parent()?.canonicalize().ok()?.join(nombre))
        });
        let mut nombre = canonica
            .unwrap_or_else(|| ruta_bd.to_path_buf())
            .into_os_string();
        nombre.push(".engram-lock");
        PathBuf::from(nombre)
    }

    /// `<raíz>/.env`: cada entry-point de Node hace este mismo `join`; aquí vive una vez.
    pub fn archivo_env(&self) -> PathBuf {
        self.raiz.join(".env")
    }

    /// `<raíz>/data/hive-identity.json`: la identidad del nodo de la Colmena (clave privada y
    /// carnet). Es la MISMA ruta que usa Node para que un nodo que pasa de 4.x a 5.0 conserve su
    /// alta sin migrar nada; su escritura es de `colmena::identidad`.
    pub fn identidad_colmena(&self) -> PathBuf {
        self.datos().join("hive-identity.json")
    }

    /// `<raíz>/data/update-check.json`: la caché de la comprobación de versión. Es la MISMA ruta
    /// que usa Node para que una instalación que pasa de 4.x a 5.0 conserve su caché; su lectura
    /// y su escritura son de `actualizador::cache`.
    pub fn cache_de_actualizacion(&self) -> PathBuf {
        self.datos().join("update-check.json")
    }

    /// `<raíz>/data/extension`: dónde deja `engram actualizar --extension` la VSIX verificada
    /// cuando no se le da `--destino`. Es carpeta de descargas PROPIA (una VSIX previa que no
    /// cumple su huella se reemplaza), de modo que no mezcla nada del usuario.
    pub fn carpeta_de_extension(&self) -> PathBuf {
        self.datos().join("extension")
    }

    /// `<raíz>/skills`: dónde el instalador materializa las skills que el ejecutable lleva
    /// incrustadas (`<carpeta>/SKILL.md`) para que `~/.claude/skills/<nombre>` tenga una carpeta
    /// real a la que apuntar. Es carpeta PROPIA del motor (no guarda nada del usuario: se rehace
    /// con cada `instalar`), así que la desinstalación la borra con él y no con los datos.
    pub fn carpeta_de_skills(&self) -> PathBuf {
        self.raiz.join("skills")
    }

    /// Log JSONL del canary (`hookLogPath`). `valor` es `ENGRAM_HOOK_LOG` tal cual
    /// (o `None` si no está definida).
    ///
    /// Recorta el valor; `0` u `off` (sin distinguir mayúsculas) desactivan el canary
    /// y devuelven `None`; cualquier otro valor no vacío es la ruta tal cual; vacío o
    /// ausente da `<raíz>/data/hook.log`. Por qué hay un default portable: antes la
    /// instalación escribía una ruta absoluta en el `.env` y un repo movido dejaba la
    /// variable rancia en silencio.
    pub fn log_hook(&self, valor: Option<&str>) -> Option<PathBuf> {
        let crudo = recortar_js(valor.unwrap_or(""));
        if crudo == "0" || crudo.eq_ignore_ascii_case("off") {
            return None;
        }
        if !crudo.is_empty() {
            return Some(PathBuf::from(crudo));
        }
        Some(self.datos().join("hook.log"))
    }

    /// Base de datos SQLite (`resolveDbPath`). `valor` es `MCP_MEMORY_DB` tal cual:
    /// si está definida y NO vacía se usa sin recortar (el `||` de Node trata la
    /// cadena vacía como ausente); si no, `<raíz>/data/memories.db`. Se evalúa en cada
    /// llamada y no se cachea, para que tests y arneses puedan cambiar la variable.
    ///
    /// Es la regla pura (sin leer entorno ni `.env`): el producto pide la base con
    /// [`Rutas::base_de`] o [`Rutas::base_de_la_instalacion`]; esta la usa directamente solo
    /// quien aplica la regla a la variable de OTRA instalación (el relevo desde Node).
    pub fn ruta_bd(&self, valor: Option<&str>) -> PathBuf {
        match valor.filter(|v| !v.is_empty()) {
            Some(v) => PathBuf::from(v),
            None => self.datos().join("memories.db"),
        }
    }

    /// Base del corpus con una `config` que YA lleva el `.env` cargado (demonio, hooks,
    /// instalador): lee `MCP_MEMORY_DB` ([`VARIABLE_BD`]) y aplica [`Rutas::ruta_bd`]. Existe para
    /// que el nombre de la variable viva en un solo sitio.
    pub fn base_de(&self, config: &Config) -> PathBuf {
        self.ruta_bd(config.texto(VARIABLE_BD))
    }

    /// Base del corpus para un proceso que parte del entorno crudo (la consola): precedencia
    /// entorno > `.env` de la raíz > `<raíz>/data/memories.db`. La opción `--db`, que manda sobre
    /// todo esto, la aplica quien la lee (`opción.map_or_else(…)`) porque cada orden tiene su
    /// propio código de salida.
    ///
    /// Por qué carga el `.env`: el demonio lo carga antes de elegir su base; si la consola
    /// no lo hiciera, con `MCP_MEMORY_DB` solo en el `.env` abriría OTRO corpus que el demonio
    /// y dos procesos escribirían bases distintas. Con la variable ya en el entorno no hace
    /// falta localizar la raíz (un ejecutable suelto, sin instalación al lado, sigue
    /// funcionando). Un `.env` ilegible se ignora: el demonio lo avisa al arrancar.
    ///
    /// # Errors
    /// [`ErrorRutas`] si hay que localizar la raíz y no se encuentra.
    pub fn base_de_la_instalacion(config: &Config) -> Result<PathBuf, ErrorRutas> {
        if let Some(v) = config.definida(VARIABLE_BD) {
            return Ok(PathBuf::from(v));
        }
        Ok(Self::detectar()?.base_con_env(config))
    }

    /// Como [`Rutas::base_de_la_instalacion`] con la raíz ya localizada: separa lo comprobable
    /// (el `.env` de esta raíz) de la búsqueda de la raíz por el ejecutable. También para quien ya
    /// tiene la raíz (los hooks).
    pub(crate) fn base_con_env(&self, config: &Config) -> PathBuf {
        let mut con_env = config.clone();
        let _ = con_env.cargar_env(&self.archivo_env());
        self.base_de(&con_env)
    }

    /// GGUF del embebedor. `valor` es `ENGRAM_QWEN_GGUF` tal cual: definida y no vacía, la ruta
    /// sin tocar (el `||` de `embed.js`); si no, `<raíz>/data/models/` con el nombre canónico que
    /// también esperan `health`, `admin.status` y el instalador.
    pub fn modelo_embebedor(&self, valor: Option<&str>) -> PathBuf {
        self.modelo(valor, MODELO_EMBEBEDOR)
    }

    /// GGUF del reranker. `valor` es `ENGRAM_RERANKER_GGUF` tal cual, con la misma regla que
    /// [`Rutas::modelo_embebedor`] (`ggufPath` de `reranker.js`).
    pub fn modelo_reranker(&self, valor: Option<&str>) -> PathBuf {
        self.modelo(valor, MODELO_RERANKER)
    }

    /// `<raíz>/data/models`: dónde viven los GGUF por defecto. Son descargas del propio motor (no
    /// datos del usuario): la desinstalación los borra junto con el motor.
    pub fn carpeta_de_modelos(&self) -> PathBuf {
        self.datos().join("models")
    }

    fn modelo(&self, valor: Option<&str>, nombre: &str) -> PathBuf {
        match valor.filter(|v| !v.is_empty()) {
            Some(v) => PathBuf::from(v),
            None => self.carpeta_de_modelos().join(nombre),
        }
    }
}

/// Variable que mueve la base del corpus (el nombre lo conoce solo [`Rutas`]).
pub const VARIABLE_BD: &str = "MCP_MEMORY_DB";

/// Nombre canónico del GGUF del embebedor en `data/models/`.
pub const MODELO_EMBEBEDOR: &str = "Qwen3-Embedding-0.6B-Q8_0.gguf";

/// Nombre canónico del GGUF del reranker en `data/models/`.
pub const MODELO_RERANKER: &str = "bge-reranker-v2-m3-Q8_0.gguf";

#[cfg(test)]
mod pruebas {
    use super::*;

    fn r() -> Rutas {
        Rutas::desde_raiz("/raiz")
    }

    #[test]
    fn directorio_personal_por_plataforma_y_sin_mayusculas_en_windows() {
        let c = Config::desde_pares([("Userprofile", "C:/ana"), ("HOME", "/casa")]);
        // Windows acepta cualquier capitalización de la clave; Posix solo la exacta.
        assert_eq!(
            directorio_personal_de(Plataforma::Windows, &c).as_deref(),
            Some("C:/ana")
        );
        assert_eq!(
            directorio_personal_de(Plataforma::Posix, &c).as_deref(),
            Some("/casa")
        );
        let minusculas = Config::desde_pares([("home", "/x")]);
        assert_eq!(directorio_personal_de(Plataforma::Posix, &minusculas), None);
        // La exacta manda y una vacía no vale.
        let ambas = Config::desde_pares([("USERPROFILE", "C:/a"), ("userprofile", "C:/b")]);
        assert_eq!(
            directorio_personal_de(Plataforma::Windows, &ambas).as_deref(),
            Some("C:/a")
        );
        let vacia = Config::desde_pares([("USERPROFILE", "")]);
        assert_eq!(directorio_personal_de(Plataforma::Windows, &vacia), None);
    }

    #[test]
    fn datos_tiene_un_solo_dueno_del_literal() {
        assert_eq!(r().datos(), datos_de(Path::new("/raiz")));
        assert_eq!(
            r().cache_de_actualizacion(),
            r().datos().join("update-check.json")
        );
    }

    #[test]
    fn espejo_de_preferencias() {
        let clave = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
        let c = Config::desde_pares([(clave, "/casa")]);
        assert_eq!(directorio_personal(&c).as_deref(), Some("/casa"));
        assert_eq!(
            ruta_espejo_preferencias(&c),
            Some(Path::new("/casa").join(".claude").join(BASENAME_ESPEJO))
        );
        // La variable propia manda sobre el directorio del sistema.
        let c = Config::desde_pares([(clave, "/casa"), ("ENGRAM_PREFS_MIRROR_HOME", "/otra")]);
        assert_eq!(
            ruta_espejo_preferencias(&c),
            Some(Path::new("/otra").join(".claude").join(BASENAME_ESPEJO))
        );
        let vacia = Config::desde_pares([(clave, "")]);
        assert_eq!(directorio_personal(&vacia), None);
        assert_eq!(ruta_espejo_preferencias(&vacia), None);
    }

    #[test]
    fn rutas_derivadas() {
        assert_eq!(r().archivo_env(), Path::new("/raiz").join(".env"));
        assert_eq!(
            r().identidad_colmena(),
            Path::new("/raiz").join("data").join("hive-identity.json")
        );
        assert_eq!(r().raiz(), Path::new("/raiz"));
    }

    #[test]
    fn log_hook_reglas() {
        let defecto = Some(Path::new("/raiz").join("data").join("hook.log"));
        assert_eq!(r().log_hook(None), defecto);
        assert_eq!(r().log_hook(Some("")), defecto);
        assert_eq!(r().log_hook(Some("   ")), defecto);
        assert_eq!(r().log_hook(Some("0")), None);
        assert_eq!(r().log_hook(Some(" OFF ")), None);
        assert_eq!(r().log_hook(Some("Off")), None);
        assert_eq!(
            r().log_hook(Some(" /x/y.log ")),
            Some(PathBuf::from("/x/y.log"))
        );
        assert_eq!(r().log_hook(Some("offf")), Some(PathBuf::from("offf")));
    }

    #[test]
    fn ruta_bd_reglas() {
        assert_eq!(
            r().ruta_bd(None),
            Path::new("/raiz").join("data").join("memories.db")
        );
        assert_eq!(
            r().ruta_bd(Some("")),
            Path::new("/raiz").join("data").join("memories.db")
        );
        assert_eq!(r().ruta_bd(Some(" /otra.db ")), PathBuf::from(" /otra.db "));
    }

    /// Tabla de la regla de la base: variable (vacía = ausente, sin recortar, relativa tal cual)
    /// y `.env` de la raíz, que cede ante el entorno. La opción `--db` no es de este dueño.
    #[test]
    fn base_de_la_instalacion_tabla() {
        let raiz = std::env::temp_dir().join(format!("engram-motor-bd-{}", std::process::id()));
        std::fs::create_dir_all(&raiz).unwrap();
        let rutas = Rutas::desde_raiz(&raiz);
        let defecto = raiz.join("data").join("memories.db");
        let con = |pares: &[(&str, &str)]| Config::desde_pares(pares.iter().copied());

        // Sin variable ni `.env`: el defecto bajo la raíz.
        assert_eq!(rutas.base_con_env(&con(&[])), defecto);
        // Vacía cuenta como ausente; absoluta y relativa se devuelven tal cual (sin recortar).
        assert_eq!(rutas.base_de(&con(&[(VARIABLE_BD, "")])), defecto);
        assert_eq!(
            rutas.base_de(&con(&[(VARIABLE_BD, "/a/b.db")])),
            PathBuf::from("/a/b.db")
        );
        assert_eq!(
            rutas.base_de(&con(&[(VARIABLE_BD, "rel/b.db")])),
            PathBuf::from("rel/b.db")
        );
        // Con la variable en el entorno no se necesita la raíz.
        assert_eq!(
            Rutas::base_de_la_instalacion(&con(&[(VARIABLE_BD, "/e.db")])).unwrap(),
            PathBuf::from("/e.db")
        );

        // El `.env` de la raíz fija la base si el entorno no dice nada; el entorno manda.
        std::fs::write(
            raiz.join(".env"),
            "MCP_MEMORY_DB=/del/env.db
",
        )
        .unwrap();
        assert_eq!(rutas.base_con_env(&con(&[])), PathBuf::from("/del/env.db"));
        assert_eq!(
            rutas.base_con_env(&con(&[(VARIABLE_BD, "/e.db")])),
            PathBuf::from("/e.db")
        );
        // Variable vacía en el entorno: `cargar_env` no pisa lo definido y vale el defecto.
        assert_eq!(rutas.base_con_env(&con(&[(VARIABLE_BD, "")])), defecto);
        std::fs::remove_dir_all(&raiz).unwrap();
    }

    #[test]
    fn busqueda_de_raiz_en_carpetas_temporales() {
        let base = std::env::temp_dir().join(format!("engram-motor-rutas-{}", std::process::id()));
        let honda = base.join("a").join("b").join("c");
        std::fs::create_dir_all(&honda).unwrap();
        // Un package.json ajeno y otro ilegible por debajo no cuentan como raíz.
        std::fs::write(
            base.join("a").join("b").join("package.json"),
            r#"{"name":"otro"}"#,
        )
        .unwrap();
        std::fs::write(honda.join("package.json"), "no es json").unwrap();
        // Sin raíz de Engram por encima (la carpeta temporal no la tiene): error tipado.
        let sin = Rutas::desde_ubicacion(&honda);
        std::fs::write(
            base.join("a").join("package.json"),
            format!(r#"{{"name":"{NOMBRE_PAQUETE}"}}"#),
        )
        .unwrap();
        let con = Rutas::desde_ubicacion(&honda).unwrap();
        assert_eq!(con.raiz(), base.join("a"));
        std::fs::remove_dir_all(&base).unwrap();
        assert!(matches!(sin, Err(ErrorRutas::RaizNoEncontrada { .. })));
    }

    #[test]
    fn raiz_de_una_instalacion_sin_repositorio() {
        let base =
            std::env::temp_dir().join(format!("engram-motor-rutas-5-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let bin = base.join("inst").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        // Sin marcador, el padre de un `bin/` NO es raíz (`/usr/local/bin`, `~/.cargo/bin`).
        assert!(matches!(
            Rutas::desde_ubicacion(&bin),
            Err(ErrorRutas::RaizNoEncontrada { .. })
        ));
        instalacion::marcar(&base.join("inst")).unwrap();
        assert_eq!(
            Rutas::desde_ubicacion(&bin).unwrap().raiz(),
            base.join("inst")
        );
        // Solo el padre inmediato de una carpeta `bin` exacta.
        let hondo = bin.join("hondo");
        std::fs::create_dir_all(&hondo).unwrap();
        assert!(Rutas::desde_ubicacion(&hondo).is_err());
        let otra = base.join("inst").join("otra");
        std::fs::create_dir_all(&otra).unwrap();
        assert!(Rutas::desde_ubicacion(&otra).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }
}
