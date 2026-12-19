//! Qué es una instalación de Node 4.x de Engram y cuál es la del usuario. Solo LEE.
//!
//! Dueño de dos reglas: el criterio de «esto es una instalación de Node» y la comparación de rutas
//! de esa instalación (qué hay dentro de ella, si una entrada de arranque apunta a ella, si un
//! argumento de una línea de órdenes es uno de sus guiones). Nadie más las recalcula.
//!
//! Criterio de reconocimiento: `package.json` con el nombre de Engram Y `src/server.js` Y
//! `bin/init-engram.js` Y una versión de la serie 4 o anterior. Un `package.json` con el nombre
//! no basta: un clon de desarrollo de 5.0 lo cumple también, y lo distinguen `src/server.js`
//! (que 5.0 no tiene) y la versión.
//!
//! Señales de las que sale un candidato, de más a menos fiable: la carpeta que el usuario indica
//! (`--desde`), el directorio de trabajo y sus ancestros, las raíces a las que apuntan las
//! entradas viejas que Node dejó en la configuración de los clientes (las recoge
//! `instalador::rastro_node`; aquí solo se validan) y la raíz que dejó registrada una entrada de
//! arranque de otra instalación. Tras ellas, y solo si ninguna dio candidata (lo decide
//! [`super::origen`], que rellena esta pista): la raíz de origen del sello de un relevo ya hecho.
//! NO se miran los procesos en marcha: que uno esté vivo no debe decidir el origen de una migración
//! de datos. No se escanea el disco: un candidato que nadie señala no existe.
//!
//! Una carpeta indicada expresamente MANDA SIEMPRE (un solo criterio para `engram relevo --desde`,
//! `--trasladar-desde` y la búsqueda de `--hallar`): las demás 4.x que se vean no la sustituyen ni
//! la vuelven ambigua; se devuelven aparte ([`Hallazgo::otras`]) para avisar de que existen. Antes
//! el relevo las sumaba y, con dos 4.x visibles, `--desde` respondía «hay varias, indica cuál con
//! --desde»: un callejón sin salida (D-738). Una indicada que no vale se descarta con su motivo y
//! tampoco se sustituye por otra.
//!
//! Puerta pública: [`buscar`], [`Pistas`], [`Hallazgo`], [`InstalacionNode`], [`Evidencia`].

use crate::actualizador::version::Version;
use crate::config::Config;
use crate::modelos::descarga::Modelo;
use crate::rutas::identidad::{canonica, clave, misma_ruta, resolver_real, resto_dentro_de_con};
use crate::rutas::{Rutas, VARIABLE_BD};
use std::path::{Path, PathBuf};

/// Por qué se considera candidata una carpeta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidencia {
    /// La indicó el usuario con `--desde`.
    Indicada,
    /// Es el directorio de trabajo o uno de sus ancestros.
    DirectorioDeTrabajo,
    /// Una entrada de arranque del sistema apunta a ella.
    EntradaDeArranque,
    /// Una entrada de un cliente (servidor MCP o hook de Node) apunta a ella.
    EntradaDeCliente,
    /// Es la raíz de origen que anotó el sello de un relevo ya hecho en la instalación nueva.
    SelloDelTraslado,
}

impl Evidencia {
    /// Texto para el usuario.
    pub fn texto(self) -> &'static str {
        match self {
            Self::Indicada => "indicada con --desde",
            Self::DirectorioDeTrabajo => "es el directorio de trabajo o un ancestro",
            Self::EntradaDeArranque => "una entrada de arranque del sistema apunta a ella",
            Self::EntradaDeCliente => "una entrada de un cliente (MCP o hooks) apunta a ella",
            Self::SelloDelTraslado => "es el origen anotado en el sello de un relevo ya hecho",
        }
    }
}

/// Dónde mirar. Todo son datos ya conocidos por quien llama: el hallazgo no lee el entorno.
#[derive(Debug, Clone, Default)]
pub struct Pistas {
    /// Carpeta indicada por el usuario.
    pub indicada: Option<PathBuf>,
    /// Directorios cuyo cuerpo y ancestros se miran (el directorio de trabajo y el de lanzamiento).
    pub directorios: Vec<PathBuf>,
    /// Raíz que dejó registrada una entrada de arranque ajena, si la hay.
    pub entrada_de_arranque: Option<PathBuf>,
    /// Raíces a las que apuntan entradas de Node en la configuración de los clientes.
    pub entradas_de_cliente: Vec<PathBuf>,
    /// Valor de `MCP_MEMORY_DB` en el entorno del proceso, si está definida (aunque esté vacía).
    /// La 4.x lo antepone a su `.env` (su `loadEnv` no pisa lo que ya trae el entorno), así que
    /// localizar su base sin él miraría otro fichero.
    pub base_del_entorno: Option<String>,
    /// Raíz de origen que anotó el sello de la instalación nueva, si la hay. Tras un relevo hecho los
    /// clientes ya no apuntan a la 4.x y esta es la única señal que queda de ella.
    pub sello: Option<PathBuf>,
}

/// Una instalación de Node confirmada.
#[derive(Debug, Clone)]
pub struct InstalacionNode {
    raiz: PathBuf,
    version: Version,
    config: Config,
    evidencias: Vec<Evidencia>,
}

impl InstalacionNode {
    /// Carpeta raíz de la instalación.
    pub fn raiz(&self) -> &Path {
        &self.raiz
    }

    /// Versión declarada en su `package.json`.
    pub fn version(&self) -> Version {
        self.version
    }

    /// Por qué se encontró (puede ser por varias señales).
    pub fn evidencias(&self) -> &[Evidencia] {
        &self.evidencias
    }

    /// Configuración propia de esa instalación: su `.env` y, del entorno del proceso, SOLO
    /// `MCP_MEMORY_DB` (con la precedencia de la 4.x, ver [`Pistas::base_del_entorno`]). Nada más
    /// del entorno: la ruta de un modelo de otra instalación no debe colarse en esta.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Sus rutas por defecto (la misma disposición que la de 5.0, así que las pide su dueño).
    pub fn rutas(&self) -> Rutas {
        Rutas::desde_raiz(&self.raiz)
    }

    /// Ruta del corpus como la resuelve la 4.x (`resolveDbPath`): `MCP_MEMORY_DB` del entorno si
    /// está definida, si no la de su `.env`; vacía o ausente, su sitio por defecto. Una relativa se
    /// resuelve contra la raíz de la 4.x: quien abre la base en la 4.x es su demonio, que se lanza
    /// con la raíz como directorio de trabajo y recibe la ruta tal cual. Antes se dejaba relativa y
    /// el relevo la buscaba contra SU directorio de trabajo: otra base, o ninguna.
    pub fn base(&self) -> PathBuf {
        self.anclar(self.rutas().base_de(&self.config))
    }

    /// `ruta` tal como la ve la 4.x: una relativa cuelga de su raíz (su demonio arranca ahí), una
    /// absoluta se queda igual. Dueño único de esa regla: quien decide si una ruta de un `.env` de
    /// la 4.x cae dentro de ella debe preguntar por la ruta ya anclada, no por su texto.
    pub fn anclar(&self, ruta: PathBuf) -> PathBuf {
        if ruta.is_relative() {
            self.raiz.join(ruta)
        } else {
            ruta
        }
    }

    /// Ruta del GGUF de `modelo` según su `.env` o su sitio por defecto.
    pub fn modelo(&self, modelo: Modelo) -> PathBuf {
        modelo.ruta(&self.config, &self.raiz)
    }

    /// Ruta de `ruta` relativa a esta instalación si cae dentro de ella (sin tocar el disco: una
    /// ruta de un `.env` puede apuntar a algo que ya no existe). `None` si cae fuera o es relativa.
    pub fn contiene(&self, ruta: &str) -> Option<PathBuf> {
        // La regla de contención es una sola, la del instalador (identidad real de la ruta y la
        // barra como frontera): antes había aquí una copia que miraba `is_absolute` donde aquella
        // mira `has_root` y no resolvía la raíz; dos reglas para la misma pregunta.
        resto_dentro_de_con(ruta, &self.raiz.to_string_lossy(), resolver_real).map(PathBuf::from)
    }

    /// ¿Es `ruta` esta misma instalación? Compara identidades reales: la raíz se guarda
    /// canonicalizada (`buscar`) y `ruta` puede llegar por un enlace (`/var` → `/private/var` en
    /// macOS) o con nombre corto de Windows (`RUNNER~1`); comparar textos las daba por distintas.
    pub fn es_la_misma(&self, ruta: &Path) -> bool {
        misma_ruta(ruta, &self.raiz)
    }

    /// ¿Es `ruta` su base, o cae dentro de su carpeta? Con la misma identidad real que
    /// [`Self::es_la_misma`]. Lo que una base de la instalación nueva NUNCA puede ser: abrirla la
    /// migraría dentro de la 4.x.
    pub fn es_suya(&self, ruta: &Path) -> bool {
        self.es_su_base(ruta) || self.contiene(&ruta.to_string_lossy()).is_some()
    }

    /// ¿Es `ruta` exactamente su base ([`Self::base`]), con la misma identidad real que
    /// [`Self::es_la_misma`]?
    pub fn es_su_base(&self, ruta: &Path) -> bool {
        misma_ruta(ruta, &self.base())
    }

    /// ¿Es `argumento` (uno de la línea de órdenes de un proceso) el guion `relativo` de ESTA
    /// instalación (`<raíz>/<relativo>`, p. ej. `bin/hook-oido.js`)? Es lo que reconoce a sus
    /// procesos para cerrarlos o esperar a que se cierren antes del traslado (el catálogo de guiones
    /// es de `super::procesos`), así que la regla es estricta: ruta absoluta y la MISMA (con la
    /// identidad real de [`Self::es_la_misma`]); el guion de otra instalación, uno relativo (no se
    /// sabe contra qué carpeta) o un argumento que solo lo contiene (`node "<guion>"` de un
    /// intérprete de órdenes intermedio, que muere solo al morir el proceso) no lo son.
    pub fn es_su_guion(&self, argumento: &str, relativo: &Path) -> bool {
        let ruta = Path::new(argumento.trim());
        // Filtro barato antes de tocar el disco: solo se canonicaliza lo que se llama como el guion.
        let nombre = ruta.file_name().map(|n| clave(&n.to_string_lossy()));
        let esperado = relativo.file_name().map(|n| clave(&n.to_string_lossy()));
        ruta.is_absolute()
            && nombre.is_some()
            && nombre == esperado
            && misma_ruta(ruta, &self.raiz.join(relativo))
    }

    /// Como [`Self::es_su_guion`] pero sobre la LÍNEA de órdenes entera de un proceso, para el caso
    /// en que el sistema no da los argumentos exactos (macOS: `ps` los une con espacios).
    ///
    /// Causa raíz: con la 4.x en una ruta con espacios (`/Users/x/Mis Proyectos/Engram`) el
    /// argumento llegaba partido en trozos y ninguno era la ruta del guion, así que el relevo no
    /// veía sus procesos y podía trasladar con un cliente vivo escribiendo en la base vieja.
    ///
    /// Invariante: solo se aplica si la raíz contiene espacios en blanco (si no, los argumentos
    /// exactos ya bastan y esta vía no se consulta) y es ESTRICTA para no confundir un proceso ajeno
    /// (ver [`Self::tras_la_raiz`]): el programa debe ser `node` y la línea debe contener
    /// `<raíz>/<relativo>` precedido de blanco y seguido de blanco o del final. Sin coincidencias
    /// parciales de ruta. macOS no está probado en un Mac real.
    pub fn es_su_guion_en_linea(&self, linea: &str, relativo: &Path) -> bool {
        let relativo = relativo.to_string_lossy().replace('\\', "/");
        self.tras_la_raiz(linea, &relativo)
            .iter()
            .any(|resto| resto.is_empty())
    }

    /// El hook (`bin/hook-*.js`, salvo el oído, que está en el catálogo) de esta instalación que
    /// lleva la línea de órdenes `linea`, relativo a la raíz: la versión por línea de los hooks que
    /// reconoce `super::procesos` por argumentos (mismas reglas que [`Self::es_su_guion_en_linea`]).
    pub fn hook_en_linea(&self, linea: &str) -> Option<PathBuf> {
        self.tras_la_raiz(linea, "bin/hook-")
            .iter()
            .filter(|resto| !resto.contains('/'))
            .find_map(|resto| relativo_de_hook(&format!("hook-{resto}")))
    }

    /// Si `argumento` es un hook (`bin/hook-*.js`, el oído incluido) de ESTA instalación por
    /// argumento exacto: su ruta relativa a la raíz. La regla «es un hook de `bin/`» (nombre y
    /// carpeta) es de [`relativo_de_hook`] y la de la ruta de [`Self::es_su_guion`]: aquí solo se
    /// juntan, para que `super::procesos` no tenga una copia de la primera.
    pub fn hook(&self, argumento: &str) -> Option<PathBuf> {
        let nombre = Path::new(argumento.trim()).file_name()?.to_string_lossy();
        let relativo = relativo_de_hook(&nombre)?;
        self.es_su_guion(argumento, &relativo).then_some(relativo)
    }

    /// Lo que sigue a `<raíz>/<bajo>` hasta el siguiente blanco, en cada aparición de ese texto en
    /// `linea` que va precedida de un blanco. Vacío si la raíz no tiene blancos o si el programa (el
    /// primer campo de la línea, por su nombre base) no es el que lanza la 4.x: así un editor que
    /// solo abre el fichero (`vim <guion>`) no cuenta.
    fn tras_la_raiz<'a>(&self, linea: &'a str, bajo: &str) -> Vec<&'a str> {
        let raiz = self.raiz.to_string_lossy();
        let es_node = linea
            .split_whitespace()
            .next()
            .and_then(|programa| programa.rsplit('/').next())
            == Some(PROGRAMA_DE_LA_4X);
        if !es_node || !raiz.contains(char::is_whitespace) {
            return Vec::new();
        }
        let prefijo = format!("{}/{bajo}", raiz.trim_end_matches('/'));
        linea
            .match_indices(&prefijo)
            .filter(|(i, _)| linea[..*i].ends_with(char::is_whitespace))
            .map(|(i, _)| {
                linea[i + prefijo.len()..]
                    .split(char::is_whitespace)
                    .next()
                    .unwrap_or_default()
            })
            .collect()
    }
}

/// Dueño de la regla «es un hook de `bin/`»: un fichero llamado `hook-*.js` (sin distinguir
/// mayúsculas en la extensión ni el prefijo) directamente bajo `bin/`. Devuelve su ruta relativa
/// con el nombre tal cual. Que de verdad cuelgue de `bin/` de una raíz lo comprueba quien compara
/// la ruta con la raíz (`es_su_guion`): una subcarpeta (`bin/otra/hook-x.js`) no es la misma ruta.
fn relativo_de_hook(nombre: &str) -> Option<PathBuf> {
    let minusculas = nombre.to_lowercase();
    (minusculas.starts_with("hook-") && minusculas.ends_with(".js"))
        .then(|| Path::new("bin").join(nombre))
}

/// Programa que lanza los guiones de la 4.x (`node <guion>`): el de las entradas que Node escribió
/// en los clientes. Solo lo exige el reconocimiento por línea, que sin él no distingue un proceso
/// de la 4.x de uno que solo menciona su ruta.
const PROGRAMA_DE_LA_4X: &str = "node";

/// Resultado de mirar una carpeta.
#[derive(Debug)]
enum Mirada {
    /// No tiene nada de Engram de Node: ni se menciona.
    Ajena,
    /// Parece de Engram pero no es una instalación de Node que se pueda relevar; el motivo.
    Descartada(String),
    /// Es una instalación de Node.
    Node(Box<InstalacionNode>),
}

/// Mira `dir` con el criterio del módulo.
fn mirar(dir: &Path, base_del_entorno: Option<&str>) -> Mirada {
    let rutas = Rutas::desde_raiz(dir);
    // `es_repositorio` es el dueño de «el `package.json` es el de Engram».
    if !rutas.es_repositorio() {
        return Mirada::Ajena;
    }
    // La versión de la 4.x es la de SU `package.json` (la 5.0 no lee ninguno para la suya).
    let version = crate::rutas::paquete_json(dir)
        .and_then(|p| {
            p.campo("version")
                .and_then(|v| v.como_texto().map(str::to_string))
        })
        .and_then(|v| Version::leer(&v).ok());
    let Some(version) = version else {
        return Mirada::Descartada("su package.json no declara una versión legible".to_string());
    };
    if version.mayor() >= 5 {
        return Mirada::Descartada(format!(
            "es la versión {version}, que ya no es de Node: no hay nada que relevar"
        ));
    }
    if !dir.join("src").join("server.js").is_file()
        || !dir.join("bin").join("init-engram.js").is_file()
    {
        return Mirada::Descartada(
            "le faltan src/server.js o bin/init-engram.js: no es una instalación de Node completa"
                .to_string(),
        );
    }
    // El entorno primero: `cargar_env` no pisa lo que ya hay, igual que el `loadEnv` de la 4.x.
    let mut config = Config::desde_pares(base_del_entorno.map(|v| (VARIABLE_BD, v)));
    if let Err(e) = config.cargar_env(&rutas.archivo_env()) {
        return Mirada::Descartada(format!(
            "su .env no se puede leer ({e}): sin él no se sabe dónde están sus modelos"
        ));
    }
    Mirada::Node(Box::new(InstalacionNode {
        raiz: dir.to_path_buf(),
        version,
        config,
        evidencias: Vec::new(),
    }))
}

/// Lo que encontró [`buscar`].
#[derive(Debug, Default)]
pub struct Hallazgo {
    /// Instalaciones de Node confirmadas, sin repetir (la misma carpeta por dos señales cuenta una
    /// vez, con ambas evidencias).
    pub encontradas: Vec<InstalacionNode>,
    /// Carpetas que parecían de Engram y se descartan, con el motivo. Con una carpeta indicada, solo
    /// la indicada: el descarte de una que no se usará sería ruido.
    pub descartadas: Vec<(PathBuf, String)>,
    /// Con una carpeta indicada, las OTRAS 4.x que señalan las demás pistas: no se usan (manda la
    /// indicada) y quien busca avisa de que existen. Sin indicada, siempre vacía.
    pub otras: Vec<InstalacionNode>,
}

impl Hallazgo {
    fn anadir(&mut self, dir: &Path, evidencia: Evidencia, base_del_entorno: Option<&str>) {
        let canonica = canonica(dir);
        if let Some(ya) = self
            .encontradas
            .iter_mut()
            .find(|i| i.es_la_misma(&canonica))
        {
            if !ya.evidencias.contains(&evidencia) {
                ya.evidencias.push(evidencia);
            }
            return;
        }
        if self.descartadas.iter().any(|(d, _)| d == &canonica) {
            return;
        }
        match mirar(&canonica, base_del_entorno) {
            Mirada::Ajena => {}
            Mirada::Descartada(motivo) => self.descartadas.push((canonica, motivo)),
            Mirada::Node(mut nodo) => {
                nodo.evidencias.push(evidencia);
                self.encontradas.push(*nodo);
            }
        }
    }
}

/// Busca instalaciones de Node con las señales de `pistas`. No escribe nada. Con una carpeta
/// indicada, `encontradas` es como mucho esa (ver la cabecera del módulo).
pub fn buscar(pistas: &Pistas) -> Hallazgo {
    let mut h = Hallazgo::default();
    let entorno = pistas.base_del_entorno.as_deref();
    if let Some(dir) = &pistas.indicada {
        h.anadir(dir, Evidencia::Indicada, entorno);
    }
    for inicio in &pistas.directorios {
        for dir in inicio.ancestors() {
            h.anadir(dir, Evidencia::DirectorioDeTrabajo, entorno);
        }
    }
    for dir in &pistas.entradas_de_cliente {
        h.anadir(dir, Evidencia::EntradaDeCliente, entorno);
    }
    if let Some(dir) = &pistas.entrada_de_arranque {
        h.anadir(dir, Evidencia::EntradaDeArranque, entorno);
    }
    if let Some(dir) = &pistas.sello {
        h.anadir(dir, Evidencia::SelloDelTraslado, entorno);
    }
    if let Some(indicada) = &pistas.indicada {
        let indicada = canonica(indicada);
        let (la_indicada, otras) = std::mem::take(&mut h.encontradas)
            .into_iter()
            .partition(|n| n.evidencias.contains(&Evidencia::Indicada));
        h.encontradas = la_indicada;
        h.otras = otras;
        h.descartadas.retain(|(d, _)| *d == indicada);
    }
    h
}

#[cfg(test)]
pub(crate) mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;
    use crate::instalador::ordenes_propias::GUION_OIDO;
    use crate::rutas::NOMBRE_PAQUETE;

    /// Fabrica una carpeta que cumple el criterio de Node en `dir` con la versión `version`.
    pub(crate) fn fabricar(dir: &Path, version: &str) {
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(dir.join("src").join("server.js"), "// juguete").unwrap();
        std::fs::write(dir.join("bin").join("init-engram.js"), "// juguete").unwrap();
        std::fs::write(
            dir.join("package.json"),
            format!("{{\"name\":\"{NOMBRE_PAQUETE}\",\"version\":\"{version}\"}}"),
        )
        .unwrap();
    }

    /// Solo el guion de ESTA instalación, por ruta absoluta y como argumento entero; en Windows, sin
    /// distinguir mayúsculas (el sistema de ficheros no las distingue).
    #[test]
    fn un_guion_es_el_de_esta_instalacion_y_nada_mas() {
        let c = Carpeta::nueva();
        let (raiz, otra) = (c.fichero("nodo"), c.fichero("nodo2"));
        fabricar(&raiz, "4.22.0");
        fabricar(&otra, "4.22.0");
        let nodo = buscar(&Pistas {
            indicada: Some(raiz.clone()),
            ..Pistas::default()
        })
        .encontradas
        .remove(0);
        let oido = Path::new("bin").join(GUION_OIDO);
        let servidor = Path::new("src").join("server.js");
        let texto = raiz.join(&oido).to_string_lossy().into_owned();
        assert!(nodo.es_su_guion(&texto, &oido));
        assert!(nodo.es_su_guion(&format!(" {texto}\n"), &oido));
        assert!(!nodo.es_su_guion(&format!("node \"{texto}\""), &oido));
        assert!(!nodo.es_su_guion(&otra.join(&oido).to_string_lossy(), &oido));
        assert!(!nodo.es_su_guion(
            &raiz.join("bin").join("engramd.js").to_string_lossy(),
            &oido
        ));
        assert!(!nodo.es_su_guion("bin/hook-oido.js", &oido));
        assert!(!nodo.es_su_guion("", &oido));
        assert_eq!(
            nodo.es_su_guion(&texto.to_uppercase(), &oido),
            cfg!(windows)
        );
        // Mismo nombre en otra carpeta de la misma raíz: no es ese guion.
        let server = raiz.join(&servidor).to_string_lossy().into_owned();
        assert!(nodo.es_su_guion(&server, &servidor));
        assert!(!nodo.es_su_guion(
            &raiz.join("bin").join("server.js").to_string_lossy(),
            &servidor
        ));
        assert!(!nodo.es_su_guion(&server, &oido));
    }

    /// La base sale como en la 4.x: `MCP_MEMORY_DB` del entorno manda sobre la del `.env`, y una
    /// definida pero vacía vuelve al sitio por defecto (el `||` de `resolveDbPath`), no al `.env`.
    #[test]
    fn la_base_antepone_el_entorno_al_env_como_la_4x() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("nodo");
        fabricar(&raiz, "4.22.0");
        // Rutas absolutas en esta plataforma (en Windows, `/x` no lo es y se resolvería contra la
        // raíz de la 4.x, ver la prueba siguiente).
        let del_env = c.fichero("del").join("env.db");
        let del_entorno = c.fichero("del").join("entorno.db");
        std::fs::write(
            raiz.join(".env"),
            format!("MCP_MEMORY_DB={}\nOTRA=1\n", del_env.display()),
        )
        .unwrap();
        let con = |entorno: Option<&str>| {
            buscar(&Pistas {
                indicada: Some(raiz.clone()),
                base_del_entorno: entorno.map(str::to_string),
                ..Pistas::default()
            })
            .encontradas
            .remove(0)
        };
        assert_eq!(con(None).base(), del_env);
        assert_eq!(
            con(Some(&del_entorno.to_string_lossy())).base(),
            del_entorno
        );
        let n = con(Some(""));
        assert_eq!(n.base(), n.raiz().join("data").join("memories.db"));
        assert_eq!(
            n.config().texto("OTRA"),
            Some("1"),
            "el resto del .env sigue"
        );
    }

    /// Una base relativa se resuelve contra la raíz de la 4.x (su demonio la abre desde ahí), no
    /// contra el directorio de trabajo de quien pregunta.
    #[test]
    fn una_base_relativa_es_relativa_a_la_raiz_de_la_4x() {
        let c = Carpeta::nueva();
        let raiz = c.fichero("nodo");
        fabricar(&raiz, "4.22.0");
        std::fs::write(raiz.join(".env"), "MCP_MEMORY_DB=datos/otra.db\n").unwrap();
        let n = buscar(&Pistas {
            indicada: Some(raiz.clone()),
            ..Pistas::default()
        })
        .encontradas
        .remove(0);
        assert_eq!(n.base(), n.raiz().join("datos").join("otra.db"));
    }

    #[test]
    fn se_reconoce_por_cada_senal_aislada_y_da_el_mismo_resultado() {
        let c = Carpeta::nueva();
        let nodo = c.fichero("nodo");
        fabricar(&nodo, "4.22.1");
        let dentro = nodo.join("src");
        for pistas in [
            Pistas {
                indicada: Some(nodo.clone()),
                ..Pistas::default()
            },
            Pistas {
                directorios: vec![dentro],
                ..Pistas::default()
            },
            Pistas {
                entrada_de_arranque: Some(nodo.clone()),
                ..Pistas::default()
            },
        ] {
            let h = buscar(&pistas);
            assert_eq!(h.encontradas.len(), 1, "{pistas:?}");
            assert!(h.encontradas[0].es_la_misma(&nodo));
            assert_eq!(h.encontradas[0].version(), Version::nueva(4, 22, 1));
        }
    }

    #[test]
    fn la_misma_carpeta_por_dos_senales_cuenta_una_vez_con_las_dos_evidencias() {
        let c = Carpeta::nueva();
        let nodo = c.fichero("nodo");
        fabricar(&nodo, "4.1.0");
        let h = buscar(&Pistas {
            indicada: Some(nodo.clone()),
            directorios: vec![nodo.clone()],
            entrada_de_arranque: Some(nodo.clone()),
            entradas_de_cliente: vec![nodo],
            base_del_entorno: None,
            ..Pistas::default()
        });
        assert_eq!(h.encontradas.len(), 1);
        assert_eq!(h.encontradas[0].evidencias().len(), 4);
    }

    #[test]
    fn un_package_json_solo_con_el_nombre_no_basta_y_una_5_se_descarta_con_motivo() {
        let c = Carpeta::nueva();
        // Solo el nombre: sin src/server.js ni bin/init-engram.js.
        let a = c.fichero("a");
        std::fs::create_dir_all(&a).unwrap();
        std::fs::write(
            a.join("package.json"),
            format!("{{\"name\":\"{NOMBRE_PAQUETE}\",\"version\":\"4.0.0\"}}"),
        )
        .unwrap();
        // Completa pero de la serie 5.
        let b = c.fichero("b");
        fabricar(&b, "5.0.0");
        // Ajena: no se menciona.
        let ajena = c.fichero("ajena");
        std::fs::create_dir_all(&ajena).unwrap();
        std::fs::write(ajena.join("package.json"), "{\"name\":\"otra-cosa\"}").unwrap();
        let h = buscar(&Pistas {
            directorios: vec![a, b, ajena],
            ..Pistas::default()
        });
        assert!(h.encontradas.is_empty());
        assert_eq!(h.descartadas.len(), 2, "{:?}", h.descartadas);
        assert!(h.descartadas.iter().any(|(_, m)| m.contains("faltan")));
        assert!(h.descartadas.iter().any(|(_, m)| m.contains("5.0.0")));
    }

    #[test]
    fn contiene_distingue_dentro_de_fuera_y_no_se_deja_engañar_por_un_prefijo() {
        let c = Carpeta::nueva();
        let nodo = c.fichero("engram");
        fabricar(&nodo, "4.0.0");
        let h = buscar(&Pistas {
            indicada: Some(nodo.clone()),
            ..Pistas::default()
        });
        let i = &h.encontradas[0];
        let r = i.raiz().to_string_lossy().into_owned();
        assert_eq!(
            i.contiene(&format!("{r}/data/models/m.gguf")),
            Some(PathBuf::from("data/models/m.gguf"))
        );
        assert_eq!(
            i.contiene(&format!("{r}\\data\\x")),
            Some(PathBuf::from("data/x"))
        );
        assert_eq!(i.contiene(&format!("{r}2/data")), None, "prefijo de texto");
        assert_eq!(i.contiene("/fuera/de/todo"), None);
        assert_eq!(i.contiene("relativa/ruta"), None);
    }

    /// Comprobaciones comunes de «misma identidad» para una carpeta vista por un camino distinto
    /// del canónico (enlace en Unix, nombre corto en Windows). `alias` debe existir y apuntar a
    /// `real`; `real` es la raíz fabricada.
    fn comprobar_alias(real: &Path, alias: &Path, ajena: &Path) {
        let h = buscar(&Pistas {
            indicada: Some(real.to_path_buf()),
            ..Pistas::default()
        });
        let i = &h.encontradas[0];
        assert!(i.es_la_misma(alias), "el alias es la misma carpeta");
        assert!(!i.es_la_misma(ajena));
        // Un destino que aún no existe bajo el alias cae DENTRO (guarda del relevo)...
        let nuevo = alias.join("data").join("models").join("m.gguf");
        assert_eq!(
            i.contiene(&nuevo.to_string_lossy()),
            Some(PathBuf::from("data/models/m.gguf"))
        );
        // ...y uno bajo otra carpeta no.
        assert_eq!(i.contiene(&ajena.join("x").to_string_lossy()), None);
        // Buscar por el alias da la misma instalación y sin prefijo literal en lo que ve el usuario.
        let h2 = buscar(&Pistas {
            indicada: Some(alias.to_path_buf()),
            ..Pistas::default()
        });
        assert_eq!(h2.encontradas.len(), 1);
        assert!(!h2.encontradas[0]
            .raiz()
            .to_string_lossy()
            .starts_with(r"\\?\"));
    }

    #[cfg(unix)]
    #[test]
    fn una_carpeta_vista_por_un_enlace_es_la_misma_y_contiene_lo_que_hay_dentro() {
        let c = Carpeta::nueva();
        let real = c.fichero("real");
        fabricar(&real, "4.0.0");
        let enlace = c.fichero("enlace");
        std::os::unix::fs::symlink(&real, &enlace).unwrap();
        let ajena = c.fichero("ajena");
        std::fs::create_dir_all(&ajena).unwrap();
        comprobar_alias(&real, &enlace, &ajena);
    }

    /// Nombre corto 8.3 de una carpeta existente, o `None` si el volumen no lo genera.
    #[cfg(windows)]
    fn nombre_corto(ruta: &Path) -> Option<PathBuf> {
        // El dueño del nombre corto es `instalador::nombre_corto`: aquí no se repite su FFI.
        let corto = crate::instalador::nombre_corto::del_sistema()(&ruta.to_string_lossy())?;
        let corto = PathBuf::from(corto);
        (corto != ruta).then_some(corto)
    }

    #[cfg(windows)]
    #[test]
    fn una_carpeta_vista_por_su_nombre_corto_es_la_misma_y_contiene_lo_que_hay_dentro() {
        let c = Carpeta::nueva();
        let real = c.fichero("una-instalacion-con-nombre-largo");
        fabricar(&real, "4.0.0");
        let ajena = c.fichero("ajena");
        std::fs::create_dir_all(&ajena).unwrap();
        let Some(corto) = nombre_corto(&real) else {
            eprintln!("AVISO: el volumen no genera nombres 8.3; prueba omitida");
            return;
        };
        comprobar_alias(&real, &corto, &ajena);
    }

    #[test]
    fn la_entrada_de_un_cliente_senala_una_raiz_y_una_ajena_se_ignora_sin_ruido() {
        let c = Carpeta::nueva();
        let nodo = c.fichero("nodo");
        fabricar(&nodo, "4.20.0");
        let ajena = c.fichero("ajena");
        std::fs::create_dir_all(&ajena).unwrap();
        let h = buscar(&Pistas {
            entradas_de_cliente: vec![nodo.clone(), ajena, c.fichero("no-existe")],
            ..Pistas::default()
        });
        assert_eq!(h.encontradas.len(), 1);
        assert!(h.encontradas[0].es_la_misma(&nodo));
        assert_eq!(h.encontradas[0].evidencias(), [Evidencia::EntradaDeCliente]);
        assert!(h.descartadas.is_empty(), "{:?}", h.descartadas);
    }

    #[test]
    fn una_carpeta_indicada_manda_las_demas_quedan_aparte_y_si_no_vale_no_se_sustituye() {
        let c = Carpeta::nueva();
        let (a, b, mala, quinta) = (
            c.fichero("a"),
            c.fichero("b"),
            c.fichero("mala"),
            c.fichero("quinta"),
        );
        fabricar(&a, "4.23.0");
        fabricar(&b, "4.23.0");
        fabricar(&mala, "5.0.0");
        fabricar(&quinta, "5.1.0");
        // Las mismas pistas que el relevo y la propuesta: todas las señales a la vez.
        let con = |indicada: Option<&Path>| {
            buscar(&Pistas {
                indicada: indicada.map(Path::to_path_buf),
                directorios: vec![b.clone()],
                entrada_de_arranque: None,
                entradas_de_cliente: vec![b.clone(), quinta.clone()],
                base_del_entorno: None,
                ..Pistas::default()
            })
        };
        let h = con(Some(&a));
        assert_eq!(h.encontradas.len(), 1);
        assert!(h.encontradas[0].es_la_misma(&a));
        assert_eq!(h.otras.len(), 1, "la otra 4.x visible se devuelve aparte");
        assert!(h.otras[0].es_la_misma(&b));
        assert!(h.descartadas.is_empty(), "{:?}", h.descartadas);
        // La indicada también señalada por otra pista sigue siendo una sola, la indicada.
        let h = con(Some(&b));
        assert_eq!(h.encontradas.len(), 1);
        assert!(h.otras.is_empty());
        // Una indicada que no vale se descarta con su motivo y NO se cuela la otra.
        let h = con(Some(&mala));
        assert!(h.encontradas.is_empty());
        assert_eq!(h.descartadas.len(), 1);
        assert!(h.descartadas[0].1.contains("5.0.0"));
        // Sin indicada valen todas las señales y no hay «otras».
        let h = con(None);
        assert_eq!(h.encontradas.len(), 1);
        assert!(h.otras.is_empty());
        assert_eq!(h.descartadas.len(), 1, "la 5.1 señalada se descarta");
    }
}
