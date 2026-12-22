//! Datos del producto que una instalación sin repositorio necesita en disco: el genoma y el
//! anclaje semilla de recall.
//!
//! Por qué existe (B2 del relevo): ambos se LEEN DEL DISCO en ejecución (el genoma, para que
//! editarlo lo reemplace sin recompilar, D-23; los anclajes, por su dueño `recall::anclajes`),
//! pero hasta ahora solo existían porque el repositorio los trae. Aquí el ejecutable lleva la
//! versión por defecto, incrustada en compilación DEL MISMO fichero del repositorio (una sola
//! fuente), y el instalador es el único que la escribe: cuando el fichero FALTA y, solo en el
//! genoma, cuando el del disco declara una versión ANTERIOR a la incrustada (si no, un equipo
//! actualizado conservaría los reflejos viejos). El anterior se guarda al lado antes de sustituirlo.
//!
//! Invariantes: la lectura en caliente NUNCA cae a lo incrustado (si falta, `health` lo señala y
//! `instalar` lo repara); un genoma de versión igual o mayor, o que no se entienda, no se toca, y
//! los anclajes presentes tampoco. Ninguna copia se sobrescribe.
//!
//! Su inverso en la desinstalación: las carpetas del motor ([`carpetas_del_motor`]) se borran con él
//! y la de datos ([`planificar_retirada`]) se conserva salvo orden expresa.
//!
//! Puerta pública: [`faltantes`], [`sustitucion`], [`adn_para_plan`], [`materializar`], [`memorias_activas`],
//! [`carpetas_del_motor`], [`planificar_retirada`], [`aplicar_retirada`].

use super::accion::{Accion, Efecto, Tipo};
use super::borrado::borrar_arbol;
use super::error::ErrorInstalador;
use crate::adn::{ruta_adn, Adn, ErrorAdn, VersionAdn};
use crate::almacen::{Almacen, ModoAlmacen, Opciones};
use crate::escritura_atomica;
use crate::lectura_acotada::{leer_acotado, TOPE_CONFIGURACION};
use crate::recall::anclajes::{fichero_semilla, BACKEND_POR_DEFECTO};
use crate::rutas::Rutas;
use std::path::{Path, PathBuf};

/// Un dato incrustado: dónde va bajo la raíz y su contenido exacto.
struct Semilla {
    ruta: fn(&Path) -> PathBuf,
    contenido: &'static [u8],
}

/// `include_bytes!` y no `include_str!`: lo escrito es byte a byte lo del repositorio, sin
/// reinterpretar finales de línea.
const SEMILLAS: [Semilla; 2] = [
    Semilla {
        ruta: ruta_adn,
        contenido: include_bytes!("../../../recursos/adn.json"),
    },
    Semilla {
        ruta: ruta_anclajes,
        contenido: include_bytes!("../../../data/anchors-qwen-gguf.default.json"),
    },
];

fn ruta_anclajes(raiz: &Path) -> PathBuf {
    crate::rutas::datos_de(raiz).join(fichero_semilla(BACKEND_POR_DEFECTO))
}

/// Rutas (absolutas bajo `raiz`) de los datos que faltan. Pura: no escribe.
pub fn faltantes(raiz: &Path) -> Vec<PathBuf> {
    SEMILLAS
        .iter()
        .map(|s| (s.ruta)(raiz))
        .filter(|r| !r.exists())
        .collect()
}

/// Sustitución pendiente del genoma instalado por el incrustado, que es más nuevo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sustitucion {
    /// El fichero del genoma.
    pub ruta: PathBuf,
    /// Versión que hay en disco.
    pub instalada: String,
    /// Versión que lleva el ejecutable.
    pub nueva: String,
    /// Dónde se guarda el anterior; `None` si no queda ningún nombre libre.
    pub copia: Option<PathBuf>,
}

impl Sustitucion {
    /// Lo que se le dice a quien confirma la instalación.
    pub fn aviso(&self) -> String {
        let copia = self.copia.as_ref().and_then(|c| c.file_name()).map_or_else(
            || "en una copia".to_string(),
            |n| format!("como {}", n.to_string_lossy()),
        );
        format!(
            "El genoma ADN instalado ({}) es anterior al de este ejecutable ({}): al aplicar se sustituye y el anterior se guarda {copia} ({}).",
            self.instalada,
            self.nueva,
            self.ruta.display()
        )
    }
}

/// El genoma de disco, si declara una versión anterior a la incrustada. `None` si falta, si es
/// igual o más nuevo, o si el fichero o su versión no se entienden (entonces no se toca). Pura.
pub fn sustitucion(raiz: &Path) -> Option<Sustitucion> {
    let ruta = ruta_adn(raiz);
    let instalada = Adn::cargar(&ruta).ok()?.version;
    let nueva = Adn::desde_bytes(SEMILLAS[0].contenido, &ruta).ok()?.version;
    if VersionAdn::leer(&instalada)? >= VersionAdn::leer(&nueva)? {
        return None;
    }
    let actual = leer_acotado(&ruta, TOPE_CONFIGURACION).ok()?;
    let copia = destino_de_copia(&ruta, &nueva, &actual);
    Some(Sustitucion {
        ruta,
        instalada,
        nueva,
        copia,
    })
}

/// Primer nombre `adn.json.pre-<versión>[.N]` libre, o que ya guarda exactamente `actual` (así
/// repetir no acumula copias y nunca se pisa una distinta). Lo que ocupe el nombre sin ser un
/// fichero se devuelve tal cual: la escritura fallará y el genoma no se sustituye.
fn destino_de_copia(ruta: &Path, nueva: &str, actual: &[u8]) -> Option<PathBuf> {
    let mut base = ruta.as_os_str().to_os_string();
    base.push(format!(".pre-{nueva}"));
    let numeradas = (2..1000).map(|n| {
        let mut nombre = base.clone();
        nombre.push(format!(".{n}"));
        PathBuf::from(nombre)
    });
    std::iter::once(PathBuf::from(&base))
        .chain(numeradas)
        .find(|c| !c.is_file() || std::fs::read(c).is_ok_and(|b| b == actual))
}

/// Genoma con el que PLANIFICAR la instalación: el que habrá en disco tras aplicar. Es el del
/// disco si `materializar` no lo va a tocar, y el incrustado si falta o es anterior. Así el plan es
/// el mismo antes y después de escribir y planificar no escribe nada. Es lectura de PLANIFICACIÓN;
/// la lectura en caliente sigue sin caer a lo incrustado (ver invariantes del módulo).
///
/// # Errors
/// [`ErrorAdn`] si el genoma de disco no se puede leer o el incrustado no es válido.
pub fn adn_para_plan(raiz: &Path) -> Result<Adn, ErrorAdn> {
    let ruta = ruta_adn(raiz);
    if ruta.exists() && sustitucion(raiz).is_none() {
        Adn::cargar(&ruta)
    } else {
        Adn::desde_bytes(SEMILLAS[0].contenido, &ruta)
    }
}

/// Lo que ha escrito [`materializar`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Materializado {
    /// Ficheros que faltaban.
    pub creados: Vec<PathBuf>,
    /// El genoma sustituido, si lo había anterior.
    pub sustituido: Option<Sustitucion>,
}

/// Escribe, de forma atómica, cada dato que falte bajo `raiz` y sustituye el genoma anterior al
/// incrustado, guardando antes su copia.
///
/// # Errors
/// [`ErrorInstalador`] con la ruta y la causa del primer fallo de E/S. Si falla la copia, el genoma
/// no se sustituye.
pub fn materializar(raiz: &Path) -> Result<Materializado, ErrorInstalador> {
    let mut hecho = Materializado::default();
    for s in &SEMILLAS {
        let ruta = (s.ruta)(raiz);
        // Se vuelve a mirar aquí y no se confía en un `faltantes` anterior: entre uno y otro
        // otra pasada o el usuario pueden haber creado el fichero.
        if ruta.exists() {
            continue;
        }
        let io = |e| ErrorInstalador::io(ruta.to_string_lossy(), e);
        if let Some(carpeta) = ruta.parent() {
            std::fs::create_dir_all(carpeta).map_err(io)?;
        }
        escritura_atomica::escribir(&ruta, s.contenido).map_err(io)?;
        hecho.creados.push(ruta);
    }
    if let Some(s) = sustitucion(raiz) {
        sustituir(&s)?;
        hecho.sustituido = Some(s);
    }
    Ok(hecho)
}

/// Primero la copia y solo después el genoma nuevo.
fn sustituir(s: &Sustitucion) -> Result<(), ErrorInstalador> {
    let io = |r: &Path, e| ErrorInstalador::io(r.to_string_lossy(), e);
    let actual = leer_acotado(&s.ruta, TOPE_CONFIGURACION)
        .map_err(|e| ErrorInstalador::Externo(format!("{}: {e}", s.ruta.display())))?;
    let Some(copia) = &s.copia else {
        return Err(ErrorInstalador::Externo(format!(
            "No queda nombre libre para la copia de {}: el genoma no se sustituye.",
            s.ruta.display()
        )));
    };
    if !std::fs::read(copia).is_ok_and(|b| b == actual) {
        escritura_atomica::escribir(copia, &actual).map_err(|e| {
            ErrorInstalador::Externo(format!(
                "No se pudo guardar la copia {}: {e}. El genoma {} no se ha sustituido.",
                copia.display(),
                s.ruta.display()
            ))
        })?;
    }
    escritura_atomica::escribir(&s.ruta, SEMILLAS[0].contenido).map_err(|e| io(&s.ruta, e))
}

/// Carpetas de producto del MOTOR: las de las semillas que viven fuera de `data/` (hoy `recursos/`,
/// con el genoma). A diferencia de `data/`, no guardan nada del usuario: un genoma editado a mano
/// se repone con el de serie al reinstalar, así que la desinstalación las borra con el motor.
pub fn carpetas_del_motor(raiz: &Path) -> Vec<PathBuf> {
    let datos = Rutas::desde_raiz(raiz).datos();
    SEMILLAS
        .iter()
        .filter_map(|s| (s.ruta)(raiz).parent().map(Path::to_path_buf))
        .filter(|c| !c.starts_with(&datos))
        .collect()
}

/// Cuántas memorias ACTIVAS (no sustituidas) tiene el corpus de la instalación `raiz`, leído por el
/// dueño del almacén y en solo lectura (nada se migra ni se escribe). Cero si no hay base; `None` si
/// existe y no se puede abrir o leer: quien lo muestra lo dice en vez de inventar una cifra.
pub fn memorias_activas(raiz: &Path) -> Option<i64> {
    let ruta = Rutas::desde_raiz(raiz).ruta_bd(None);
    if !ruta.is_file() {
        return Some(0);
    }
    let opciones = Opciones {
        modo: ModoAlmacen::SoloLectura,
        ..Opciones::nuevas(ruta)
    };
    let (mut almacen, _) = Almacen::abrir(opciones).ok()?;
    almacen.salud().ok().map(|s| s.memorias_activas)
}

const TITULO_DATOS: &str = "Datos del usuario (corpus, identidad de la Colmena, anclajes)";

/// Planifica qué se hace con la carpeta de datos al desinstalar: por defecto se CONSERVA (el corpus
/// es del usuario y no se borra jamás sin pedirlo expresamente) y el plan lo dice; con `borrar`
/// (`--borrar-datos`) se borra entera y el plan lo rotula sin ambigüedad. `None` si no existe.
pub fn planificar_retirada(raiz: &Path, borrar: bool) -> Option<Accion> {
    let datos = Rutas::desde_raiz(raiz).datos();
    if !datos.is_dir() {
        return None;
    }
    let ruta = datos.to_string_lossy().into_owned();
    Some(if borrar {
        Accion {
            titulo: format!("BORRAR LOS DATOS: {TITULO_DATOS}"),
            tipo: Tipo::Borrar,
            descripcion: "SE BORRARÁ TODA la carpeta de datos (el corpus de memorias, la identidad de la Colmena y los anclajes medidos). No se puede deshacer".to_string(),
            efecto: Efecto::BorrarDatos { ruta: ruta.clone() },
            ruta,
        }
    } else {
        Accion {
            titulo: TITULO_DATOS.to_string(),
            tipo: Tipo::Omitir,
            descripcion: "se CONSERVAN (el corpus no se borra nunca por defecto; para borrarlo, --borrar-datos)".to_string(),
            efecto: Efecto::Ninguno,
            ruta,
        }
    })
}

/// Aplica el borrado de la carpeta de datos.
///
/// Causa raíz (M8-01, gemelo en el árbol): antes lo que no se podía borrar solo se avisaba por la
/// consola y la acción acababa en éxito, de modo que `--borrar-datos` decía «completada» con el
/// corpus (y las claves del `.env`) todavía en disco. Igual que [`super::ficheros_md::aplicar_borrar`]: que la carpeta
/// ya no exista es el objetivo cumplido y cualquier resto es un error con su ruta, para que el
/// resumen cuente el fallo.
///
/// # Errors
///
/// [`ErrorInstalador::Externo`] con las rutas que no se pudieron borrar, para borrarlas a mano.
pub fn aplicar_retirada(ruta: &str) -> Result<(), ErrorInstalador> {
    let restos = borrar_arbol(Path::new(ruta));
    if restos.is_empty() {
        return Ok(());
    }
    let lista: Vec<String> = restos.iter().map(|r| r.display().to_string()).collect();
    Err(ErrorInstalador::Externo(format!(
        "No se pudo borrar {}: bórralo a mano.",
        lista.join(", ")
    )))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn raiz(nombre: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("engram-datos-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn lo_incrustado_es_byte_a_byte_el_fichero_del_repositorio() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        assert_eq!(
            SEMILLAS[0].contenido,
            std::fs::read(repo.join("recursos").join("adn.json")).unwrap()
        );
        assert_eq!(
            SEMILLAS[1].contenido,
            std::fs::read(repo.join("data").join("anchors-qwen-gguf.default.json")).unwrap()
        );
    }

    #[test]
    fn falta_se_crea_igual_y_presente_no_se_pisa() {
        let r = raiz("pisa");
        assert_eq!(faltantes(&r).len(), 2);
        assert_eq!(materializar(&r).unwrap().creados.len(), 2);
        assert!(faltantes(&r).is_empty());
        assert_eq!(std::fs::read(ruta_adn(&r)).unwrap(), SEMILLAS[0].contenido);
        // Editado a mano: ni se pisa ni se cuenta como creado.
        std::fs::write(ruta_adn(&r), b"editado").unwrap();
        assert_eq!(materializar(&r).unwrap(), Materializado::default());
        assert_eq!(std::fs::read(ruta_adn(&r)).unwrap(), b"editado");
        // Solo se repone el que falta.
        std::fs::remove_file(ruta_anclajes(&r)).unwrap();
        assert_eq!(materializar(&r).unwrap().creados, vec![ruta_anclajes(&r)]);
        assert_eq!(std::fs::read(ruta_adn(&r)).unwrap(), b"editado");
        let _ = std::fs::remove_dir_all(&r);
    }

    /// Un genoma válido con la versión dada.
    fn genoma(version: &str) -> Vec<u8> {
        format!(r#"{{"version":"{version}","referencia":[],"reflejos":[]}}"#).into_bytes()
    }

    fn version_incrustada() -> String {
        Adn::desde_bytes(SEMILLAS[0].contenido, Path::new("adn.json"))
            .unwrap()
            .version
    }

    fn copias(r: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(r.join("recursos"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".pre-"))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn un_genoma_anterior_se_sustituye_y_deja_copia_una_sola_vez() {
        let r = raiz("anterior");
        materializar(&r).unwrap();
        std::fs::write(ruta_adn(&r), genoma("1.9")).unwrap();
        let s = sustitucion(&r).unwrap();
        assert!(s.aviso().contains("1.9") && s.aviso().contains(&version_incrustada()));
        assert_eq!(adn_para_plan(&r).unwrap().version, version_incrustada());
        assert_eq!(
            std::fs::read(ruta_adn(&r)).unwrap(),
            genoma("1.9"),
            "planificar no escribe"
        );

        assert_eq!(materializar(&r).unwrap().sustituido, Some(s.clone()));
        assert_eq!(std::fs::read(ruta_adn(&r)).unwrap(), SEMILLAS[0].contenido);
        let copia = s.copia.unwrap();
        assert_eq!(std::fs::read(&copia).unwrap(), genoma("1.9"));
        let nombre = format!("adn.json.pre-{}", version_incrustada());
        assert_eq!(copias(&r), vec![nombre.clone()]);
        // La copia vive en una carpeta del motor: la desinstalación se la lleva.
        assert!(carpetas_del_motor(&r).contains(&copia.parent().unwrap().to_path_buf()));
        // Segunda pasada: nada.
        assert_eq!(materializar(&r).unwrap(), Materializado::default());
        // El mismo genoma viejo otra vez reutiliza su copia; uno distinto no la pisa.
        std::fs::write(ruta_adn(&r), genoma("1.9")).unwrap();
        materializar(&r).unwrap();
        assert_eq!(copias(&r), vec![nombre.clone()]);
        std::fs::write(ruta_adn(&r), genoma("1.10")).unwrap();
        materializar(&r).unwrap();
        assert_eq!(copias(&r), vec![nombre.clone(), format!("{nombre}.2")]);
        assert_eq!(std::fs::read(&copia).unwrap(), genoma("1.9"));
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn un_genoma_igual_mayor_o_ininteligible_no_se_toca() {
        let r = raiz("intocable");
        materializar(&r).unwrap();
        for contenido in [
            genoma(&version_incrustada()),
            genoma("999.0"),
            genoma("t-1"),
            b"{roto".to_vec(),
        ] {
            std::fs::write(ruta_adn(&r), &contenido).unwrap();
            assert_eq!(sustitucion(&r), None);
            assert_eq!(materializar(&r).unwrap(), Materializado::default());
            assert_eq!(std::fs::read(ruta_adn(&r)).unwrap(), contenido);
            assert!(copias(&r).is_empty());
        }
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn sin_copia_no_hay_sustitucion() {
        let r = raiz("sin-copia");
        materializar(&r).unwrap();
        std::fs::write(ruta_adn(&r), genoma("1.9")).unwrap();
        std::fs::create_dir(sustitucion(&r).unwrap().copia.unwrap()).unwrap();
        assert!(matches!(materializar(&r), Err(ErrorInstalador::Externo(_))));
        assert_eq!(std::fs::read(ruta_adn(&r)).unwrap(), genoma("1.9"));
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn un_borrado_de_datos_que_falla_es_error_y_lo_ausente_es_exito() {
        let r = raiz("retirada");
        let datos = r.join("datos");
        std::fs::create_dir_all(&datos).unwrap();
        let fichero = datos.join("corpus.db");
        std::fs::write(&fichero, b"x").unwrap();
        // Cada sistema se bloquea a su manera con el mismo efecto, un resto: Windows no borra un
        // fichero abierto sin compartir el borrado; Unix no borra en una carpeta de solo lectura.
        #[cfg(windows)]
        let _asa = {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&fichero)
                .unwrap()
        };
        #[cfg(unix)]
        let _ = {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&datos, std::fs::Permissions::from_mode(0o500))
        };
        let ruta = datos.to_string_lossy().into_owned();
        // Con privilegios de administrador la carpeta de solo lectura no impide borrar.
        #[cfg(unix)]
        let con_privilegios = std::fs::File::create(datos.join("prueba")).is_ok();
        #[cfg(windows)]
        let con_privilegios = false;
        if !con_privilegios {
            assert!(matches!(
                aplicar_retirada(&ruta),
                Err(ErrorInstalador::Externo(_))
            ));
        }
        #[cfg(windows)]
        drop(_asa);
        #[cfg(unix)]
        let _ = {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&datos, std::fs::Permissions::from_mode(0o700))
        };
        assert!(aplicar_retirada(&ruta).is_ok());
        assert!(!datos.exists());
        assert!(
            aplicar_retirada(&ruta).is_ok(),
            "lo ya ausente es el objetivo cumplido"
        );
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn el_genoma_del_plan_es_el_mismo_con_el_dato_ausente_o_presente() {
        let r = raiz("plan");
        let ausente = adn_para_plan(&r).unwrap();
        assert!(!ruta_adn(&r).exists(), "planificar no escribe");
        materializar(&r).unwrap();
        let presente = adn_para_plan(&r).unwrap();
        assert_eq!(ausente.version, presente.version);
        assert_eq!(ausente.conjunto().count(), presente.conjunto().count());
        let _ = std::fs::remove_dir_all(&r);
    }

    #[test]
    fn la_lectura_en_caliente_no_cae_a_lo_incrustado() {
        let r = raiz("caliente");
        assert!(crate::adn::Adn::de_raiz(&r).is_err());
        assert!(crate::recall::anclajes::umbrales_del_backend(
            BACKEND_POR_DEFECTO,
            &r.join("data")
        )
        .is_none());
        let _ = std::fs::remove_dir_all(&r);
    }
}
