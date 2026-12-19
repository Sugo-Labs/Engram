//! Datos del producto que una instalación sin repositorio necesita en disco: el genoma y el
//! anclaje semilla de recall.
//!
//! Por qué existe (B2 del relevo): ambos se LEEN DEL DISCO en ejecución (el genoma, para que
//! editarlo lo reemplace sin recompilar, D-23; los anclajes, por su dueño `recall::anclajes`),
//! pero hasta ahora solo existían porque el repositorio los trae. Aquí el ejecutable lleva la
//! versión por defecto, incrustada en compilación DEL MISMO fichero del repositorio (una sola
//! fuente), y el instalador es el único que la escribe, y solo si el fichero FALTA.
//!
//! Invariantes: la lectura en caliente NUNCA cae a lo incrustado (si falta, `health` lo señala y
//! `instalar` lo repara); un fichero presente, editado o no, no se pisa jamás.
//!
//! Su inverso en la desinstalación: las carpetas del motor ([`carpetas_del_motor`]) se borran con él
//! y la de datos ([`planificar_retirada`]) se conserva salvo orden expresa.
//!
//! Puerta pública: [`faltantes`], [`adn_para_plan`], [`materializar`], [`memorias_activas`], [`carpetas_del_motor`], [`planificar_retirada`],
//! [`aplicar_retirada`].

use super::accion::{Accion, Efecto, Tipo};
use super::borrado::borrar_arbol;
use super::error::ErrorInstalador;
use crate::adn::{ruta_adn, Adn, ErrorAdn};
use crate::almacen::{Almacen, ModoAlmacen, Opciones};
use crate::escritura_atomica;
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

/// Genoma con el que PLANIFICAR la instalación: el del disco si existe (editado o no) y, si falta,
/// el incrustado, que es el que `materializar` escribirá al aplicar. Así el plan es el mismo con
/// los datos ausentes o presentes y planificar no escribe nada: el instalador materializa solo tras
/// confirmar el usuario. Es lectura de PLANIFICACIÓN; la lectura en caliente sigue sin caer a lo
/// incrustado (ver invariantes del módulo).
///
/// # Errors
/// [`ErrorAdn`] si el genoma de disco no se puede leer o el incrustado no es válido.
pub fn adn_para_plan(raiz: &Path) -> Result<Adn, ErrorAdn> {
    let ruta = ruta_adn(raiz);
    if ruta.exists() {
        Adn::cargar(&ruta)
    } else {
        Adn::desde_bytes(SEMILLAS[0].contenido, &ruta)
    }
}

/// Escribe, de forma atómica, cada dato que falte bajo `raiz` y devuelve las rutas creadas. No
/// toca los que existen: puede ser un genoma editado a propósito.
///
/// # Errors
/// [`ErrorInstalador`] con la ruta y la causa del primer fallo de E/S.
pub fn materializar(raiz: &Path) -> Result<Vec<PathBuf>, ErrorInstalador> {
    let mut creadas = Vec::new();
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
        creadas.push(ruta);
    }
    Ok(creadas)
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
        assert_eq!(materializar(&r).unwrap().len(), 2);
        assert!(faltantes(&r).is_empty());
        assert_eq!(std::fs::read(ruta_adn(&r)).unwrap(), SEMILLAS[0].contenido);
        // Editado a mano: ni se pisa ni se cuenta como creado.
        std::fs::write(ruta_adn(&r), b"editado").unwrap();
        assert!(materializar(&r).unwrap().is_empty());
        assert_eq!(std::fs::read(ruta_adn(&r)).unwrap(), b"editado");
        // Solo se repone el que falta.
        std::fs::remove_file(ruta_anclajes(&r)).unwrap();
        assert_eq!(materializar(&r).unwrap(), vec![ruta_anclajes(&r)]);
        assert_eq!(std::fs::read(ruta_adn(&r)).unwrap(), b"editado");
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
