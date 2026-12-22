//! Cerrojo de la instalación: dueño ÚNICO de la exclusión entre dos pasadas del actualizador o
//! del instalador sobre la misma instalación (`data/actualizador.lock`).
//!
//! Por qué hace falta: la sustitución del ejecutable y la restauración de la base son varios
//! renombrados seguidos, anotados en un diario. Dos pasadas a la vez se pisarían: una podría ver
//! el hueco de la otra (en Windows, entre apartar y colocar no hay `bin/engram`) y «recuperarlo»,
//! o apartar una base que la otra está restaurando.
//!
//! Cómo: un cerrojo EXCLUSIVO del sistema sobre el fichero ([`std::fs::File::try_lock`], biblioteca
//! estándar; `LockFileEx` en Windows y `flock` en POSIX). Lo suelta el sistema cuando se cierra el
//! manejador, también si el proceso muere de golpe: no hay cerrojos huérfanos que «robar» por PID
//! (la especificación, 3.4, pedía un fichero con PID; saber si un PID vive exige llamadas nuevas
//! al sistema, y un PID reutilizado haría robar un cerrojo vivo).
//!
//! Tomar el cerrojo devuelve un [`Testigo`]; las operaciones que mutan `bin/` o la base durante
//! una actualización lo EXIGEN como argumento, de modo que quien llama no puede olvidarse de él.
//! Un testigo es la prueba de exclusión de la instalación cuya carpeta de datos se le dio: pasar
//! el de otra instalación es un error de programación que el tipo no impide.
//!
//! El fichero NUNCA se borra: si se borrara con el cerrojo tomado, otra pasada crearía uno nuevo
//! (otro fichero) y lo tomaría a la vez. Su contenido no importa (queda vacío).
//!
//! Quien solo necesita SABER si hay una actualización en curso (los clientes del demonio, antes de
//! lanzarlo) usa [`ocupado`]: consulta con una toma COMPARTIDA y momentánea, así que dos consultas
//! a la vez no se ven como actualización entre sí.
//!
//! Un segundo cerrojo, el del RELEVO (`data/relevo.lock`, [`tomar_relevo`] y [`relevo_en_curso`]),
//! con el mismo mecanismo: el que el demonio respeta al arrancar mientras un relevo trabaja sobre su
//! instalación (ver [`tomar_relevo`] por qué no puede ser este).
//!
//! Puerta pública: [`tomar`], [`ocupado`], [`Testigo`], [`ErrorCerrojo`], [`ruta_en`], [`FICHERO`],
//! [`tomar_relevo`], [`relevo_en_curso`], [`TestigoRelevo`], [`FICHERO_RELEVO`].

use std::fmt;
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

/// Nombre del fichero del cerrojo dentro de la carpeta `data/` de la instalación.
pub const FICHERO: &str = "actualizador.lock";

/// Ruta del cerrojo dentro de la carpeta de datos de la instalación.
pub fn ruta_en(datos: &Path) -> PathBuf {
    datos.join(FICHERO)
}

/// Por qué no se pudo tomar el cerrojo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorCerrojo {
    /// Otra pasada (otro proceso, u otro manejador de este) lo tiene tomado.
    Ocupado {
        /// Ruta del cerrojo.
        ruta: PathBuf,
    },
    /// No se pudo crear la carpeta, abrir el fichero o pedir el cerrojo.
    Io {
        /// Ruta implicada.
        ruta: PathBuf,
        /// Descripción del sistema.
        detalle: String,
    },
}

impl fmt::Display for ErrorCerrojo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ocupado { ruta } => write!(
                f,
                "otra actualización o instalación de Engram está en curso sobre esta instalación \
                 (cerrojo {}); espera a que termine y vuelve a intentarlo",
                ruta.display()
            ),
            Self::Io { ruta, detalle } => {
                write!(f, "cerrojo {}: {detalle}", ruta.display())
            }
        }
    }
}

impl std::error::Error for ErrorCerrojo {}

/// Prueba de que se tiene la exclusión de una instalación. Solo la crea [`tomar`]; el cerrojo se
/// suelta al soltar el testigo (o al morir el proceso).
#[derive(Debug)]
#[must_use = "el cerrojo se suelta al soltar el testigo"]
pub struct Testigo {
    // El cerrojo vive mientras vive este manejador: no se lee, se conserva.
    _fichero: File,
    datos: PathBuf,
}

impl Testigo {
    /// Carpeta de datos de la instalación cuyo cerrojo se tiene.
    pub fn datos(&self) -> &Path {
        &self.datos
    }
}

/// Toma el cerrojo de la instalación cuya carpeta de datos es `datos` (la crea si no existe: una
/// instalación limpia aún no la tiene y el cerrojo debe poder tomarse antes de nada). No espera:
/// si otro lo tiene, falla en el acto.
///
/// # Errors
/// [`ErrorCerrojo::Ocupado`] si otro lo tiene; [`ErrorCerrojo::Io`] si no se pudo crear la
/// carpeta, abrir el fichero o pedir el cerrojo.
pub fn tomar(datos: &Path) -> Result<Testigo, ErrorCerrojo> {
    tomar_fichero(datos, FICHERO).map(|fichero| Testigo {
        _fichero: fichero,
        datos: datos.to_path_buf(),
    })
}

/// Toma en exclusiva el cerrojo `nombre` de la carpeta `datos` (creándola si falta), sin esperar.
fn tomar_fichero(datos: &Path, nombre: &str) -> Result<File, ErrorCerrojo> {
    crate::carpeta_privada::crear(datos).map_err(|e| error_io(datos, &e))?;
    let ruta = datos.join(nombre);
    let fichero = abrir(&ruta, true).map_err(|e| error_io(&ruta, &e))?;
    match fichero.try_lock() {
        Ok(()) => Ok(fichero),
        Err(TryLockError::WouldBlock) => Err(ErrorCerrojo::Ocupado { ruta }),
        Err(TryLockError::Error(e)) => Err(error_io(&ruta, &e)),
    }
}

/// ¿Tiene alguien tomado el cerrojo de la instalación? No deja nada tomado ni crea nada: si el
/// fichero no existe nadie lo ha tomado nunca (`false`).
///
/// Por qué existe: el actualizador para el demonio bajo este cerrojo, y un hook que lo relance
/// mientras se migra o se restaura la base abriría la base a medias. La consulta vive aquí, con el
/// único dueño del fichero, y no en quien la hace, para no duplicar su apertura.
///
/// La toma es COMPARTIDA: varios clientes consultando a la vez no se estorban entre sí (con una
/// exclusiva, dos hooks simultáneos se verían ocupados el uno al otro y no lanzarían el demonio).
/// Lo único que choca con ella es la exclusiva del actualizador, y solo durante el instante de la
/// consulta: en el peor caso esa pasada recibe «ocupado» y se le pide reintentar.
///
/// # Errors
/// [`ErrorCerrojo::Io`] si el fichero existe pero no se pudo abrir o consultar; quien llama decide
/// (los clientes dejan pasar: una consulta rota no debe impedir arrancar el demonio).
pub fn ocupado(datos: &Path) -> Result<bool, ErrorCerrojo> {
    consultar(&ruta_en(datos))
}

/// La consulta compartida y momentánea de [`ocupado`] sobre el cerrojo de `ruta`.
fn consultar(ruta: &Path) -> Result<bool, ErrorCerrojo> {
    let fichero = match abrir(ruta, false) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(error_io(ruta, &e)),
    };
    match fichero.try_lock_shared() {
        // El manejador se suelta al salir y con él la toma compartida.
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(e)) => Err(error_io(ruta, &e)),
    }
}

/// Nombre del cerrojo del RELEVO dentro de la carpeta `data/` de la instalación nueva.
pub const FICHERO_RELEVO: &str = "relevo.lock";

/// Prueba de que hay un relevo en curso sobre una instalación (ver [`tomar_relevo`]). El cerrojo
/// se suelta al soltarla o al morir el proceso.
#[derive(Debug)]
#[must_use = "el cerrojo del relevo se suelta al soltar el testigo"]
pub struct TestigoRelevo {
    // El cerrojo vive mientras vive este manejador: no se lee, se conserva.
    _fichero: File,
}

/// Toma el cerrojo del relevo sobre la instalación cuya carpeta de datos es `datos` (la crea si
/// falta). Lo toma el relevo, junto al de [`tomar`], ANTES de parar el demonio de la instalación
/// nueva y lo suelta antes de su primera instalación.
///
/// Por qué un segundo fichero: un gestor de servicios (launchd con `KeepAlive`, systemd tras un
/// fallo) relanza el demonio sin pasar por ningún cliente, así que el propio demonio debe negarse
/// a abrir la base mientras dure el relevo. No puede mirar el cerrojo de [`tomar`]: el actualizador
/// rearranca el demonio a través del servicio con ese cerrojo tomado, y el demonio se negaría.
/// Mismo mecanismo (cerrojo del sistema), así que la misma caducidad: muere con el proceso, sin
/// marcas huérfanas que fechar ni PID que comprobar.
///
/// # Errors
/// [`ErrorCerrojo::Ocupado`] si otro relevo lo tiene; [`ErrorCerrojo::Io`] si no se pudo crear la
/// carpeta, abrir el fichero o pedir el cerrojo.
pub fn tomar_relevo(datos: &Path) -> Result<TestigoRelevo, ErrorCerrojo> {
    tomar_fichero(datos, FICHERO_RELEVO).map(|fichero| TestigoRelevo { _fichero: fichero })
}

/// ¿Hay un relevo en curso sobre la instalación? La consulta del demonio al arrancar (ver
/// [`tomar_relevo`]); como [`ocupado`], compartida, momentánea y sin crear nada.
///
/// # Errors
/// [`ErrorCerrojo::Io`] si el fichero existe pero no se pudo abrir o consultar.
pub fn relevo_en_curso(datos: &Path) -> Result<bool, ErrorCerrojo> {
    consultar(&datos.join(FICHERO_RELEVO))
}

/// Abre el fichero del cerrojo. Sin truncar: el contenido no importa y truncar un fichero que otro
/// tiene bloqueado fallaría en Windows antes de llegar a pedir el cerrojo.
fn abrir(ruta: &Path, crear: bool) -> std::io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(crear)
        .truncate(false)
        .open(ruta)
}

fn error_io(ruta: &Path, e: &std::io::Error) -> ErrorCerrojo {
    ErrorCerrojo::Io {
        ruta: ruta.to_path_buf(),
        detalle: e.to_string(),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::pruebas_comunes::Carpeta;

    #[test]
    fn excluye_mientras_vive_y_se_suelta_al_soltarlo() {
        let c = Carpeta::nueva();
        let datos = c.fichero("data");
        let primero = tomar(&datos).unwrap();
        assert_eq!(primero.datos(), datos);
        // Otro manejador del mismo proceso tampoco entra: el cerrojo es del manejador.
        assert_eq!(
            tomar(&datos).unwrap_err(),
            ErrorCerrojo::Ocupado {
                ruta: ruta_en(&datos)
            }
        );
        drop(primero);
        let segundo = tomar(&datos).unwrap();
        drop(segundo);
        assert!(ruta_en(&datos).is_file(), "el fichero no se borra nunca");
    }

    #[test]
    fn la_consulta_no_deja_nada_tomado_ni_crea_ficheros() {
        let c = Carpeta::nueva();
        let datos = c.fichero("data");
        // Sin fichero: nadie lo ha tomado y la consulta no lo crea.
        assert_eq!(ocupado(&datos), Ok(false));
        assert!(!ruta_en(&datos).exists());
        let testigo = tomar(&datos).unwrap();
        assert_eq!(ocupado(&datos), Ok(true));
        drop(testigo);
        assert_eq!(ocupado(&datos), Ok(false));
        // Dos consultas a la vez no se ven como actualización entre sí...
        let a = abrir(&ruta_en(&datos), false).unwrap();
        a.try_lock_shared().unwrap();
        assert_eq!(ocupado(&datos), Ok(false));
        // ...y la consulta no deja tomado el cerrojo: tras ella, tomar sigue siendo posible.
        drop(a);
        drop(tomar(&datos).unwrap());
    }

    #[test]
    fn crea_la_carpeta_de_datos_y_falla_si_no_puede() {
        let c = Carpeta::nueva();
        let datos = c.fichero("no").join("existe");
        drop(tomar(&datos).unwrap());
        // Un fichero donde debería ir la carpeta: error de E/S, no «ocupado».
        let fichero = c.fichero("soy-un-fichero");
        std::fs::write(&fichero, "x").unwrap();
        assert!(matches!(tomar(&fichero), Err(ErrorCerrojo::Io { .. })));
    }

    #[test]
    fn el_cerrojo_del_relevo_es_otro_fichero_y_se_consulta_igual() {
        let c = Carpeta::nueva();
        let datos = c.fichero("data");
        assert_eq!(relevo_en_curso(&datos), Ok(false));
        assert!(
            !datos.join(FICHERO_RELEVO).exists(),
            "la consulta no crea nada"
        );
        let relevo = tomar_relevo(&datos).unwrap();
        assert_eq!(relevo_en_curso(&datos), Ok(true));
        // Independiente del de la actualización: el actualizador puede tomar el suyo y consultarlo.
        assert_eq!(ocupado(&datos), Ok(false));
        let testigo = tomar(&datos).unwrap();
        assert!(matches!(
            tomar_relevo(&datos),
            Err(ErrorCerrojo::Ocupado { .. })
        ));
        drop(testigo);
        drop(relevo);
        assert_eq!(relevo_en_curso(&datos), Ok(false));
    }
}
