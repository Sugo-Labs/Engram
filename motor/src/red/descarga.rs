//! Descarga de un fichero a su sitio, reanudable y con huella: dueño de «dejar un fichero
//! completo y comprobado en `destino`» para quien sea (el modelo de embeddings, el ejecutable de
//! una release). No sabe qué descarga ni de dónde sale la URL.
//!
//! Qué garantiza:
//! - Un fichero ya presente (no vacío) NO se descarga ni se toca: la red no se abre.
//! - El destino nunca queda a medias: los bytes van a un fichero parcial junto al destino
//!   ([`ruta_parcial`]) y solo se renombra cuando está completo y comprobado. Un corte deja el
//!   parcial y la siguiente llamada lo REANUDA con un rango (cientos de MB no se repiten).
//! - Comprobaciones antes de renombrar: la longitud anunciada por el servidor (la hace
//!   [`descargar`]) y, si quien llama aporta una [`Huella`] esperada, esa huella. Con huella
//!   equivocada el parcial se BORRA (no se reanuda un fichero corrupto) y no queda nada en el
//!   destino.
//! - [`verificar_huella`] comprueba un fichero que ya está en disco con la misma regla, para
//!   quien conserva lo descargado entre pasadas y quiere reconfirmarlo.
//!
//! Limitaciones (D-251): una sola conexión secuencial y sin cerrojo entre procesos; dos procesos
//! que bajen a la vez el mismo destino escribirían el mismo parcial. Quien lo necesite pone su
//! propio cerrojo por encima.
//!
//! Puerta pública: [`asegurar_fichero`], [`esta_presente`], [`verificar_huella`], [`ruta_parcial`], [`Resultado`],
//! [`ErrorDescarga`].

use crate::cifra::Huella;
use crate::escritura_atomica::renombrar_duradero;
use crate::red::http::{descargar, ErrorHttp, Opciones, Peticion, Progreso};
use crate::red::url::Url;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

/// Qué pasó con el fichero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resultado {
    /// Ya estaba en su sitio: no se abrió la red.
    YaPresente,
    /// Se descargó entero.
    Descargado {
        /// Bytes del fichero final.
        bytes: u64,
        /// Bytes que ya estaban en el parcial de un intento anterior (0 si empezó de cero).
        reanudados: u64,
    },
}

/// Fallo al dejar el fichero en su sitio o al comprobarlo.
#[derive(Debug)]
pub enum ErrorDescarga {
    /// Fallo de red o de protocolo (un corte deja el parcial para reanudar).
    Red(ErrorHttp),
    /// Fallo de disco sobre una ruta.
    Disco {
        /// Ruta afectada.
        ruta: PathBuf,
        /// Causa.
        causa: io::Error,
    },
    /// La huella del fichero no es la esperada. Al descargar, el parcial ya se ha borrado.
    HuellaDistinta {
        /// Huella esperada.
        esperada: Huella,
        /// Huella obtenida.
        obtenida: Huella,
    },
}

impl fmt::Display for ErrorDescarga {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Red(e) => write!(f, "{e}"),
            Self::Disco { ruta, causa } => write!(f, "{}: {causa}", ruta.display()),
            Self::HuellaDistinta { esperada, obtenida } => write!(
                f,
                "la huella SHA-256 del fichero no coincide (esperada {esperada}, obtenida {obtenida})"
            ),
        }
    }
}

impl std::error::Error for ErrorDescarga {}

fn disco(ruta: &Path) -> impl FnOnce(io::Error) -> ErrorDescarga + '_ {
    move |causa| ErrorDescarga::Disco {
        ruta: ruta.to_path_buf(),
        causa,
    }
}

/// ¿Hay ya un fichero útil en `destino`? Un fichero vacío no es un fichero bueno: un cero de una
/// descarga rota no debe valer como «presente». Dueño único de esa regla: la usan [`asegurar_fichero`]
/// y quien decide antes de llamarla (la verificación del modelo puesto a mano).
pub fn esta_presente(destino: &Path) -> bool {
    fs::metadata(destino).is_ok_and(|m| m.is_file() && m.len() > 0)
}

/// Fichero parcial de un destino: el mismo nombre con `.parcial` detrás, en la misma carpeta (el
/// renombrado final solo es atómico dentro de un volumen).
pub fn ruta_parcial(destino: &Path) -> PathBuf {
    let mut nombre = destino.as_os_str().to_owned();
    nombre.push(".parcial");
    PathBuf::from(nombre)
}

/// Comprueba que el fichero de `ruta` tiene la huella `esperada`. Sin huella esperada no hay nada
/// que comprobar y devuelve `Ok` sin abrir el fichero: un fichero truncado o cambiado solo se
/// distingue de uno bueno contra una huella, y quien no la tiene lo sabe.
///
/// # Errors
/// [`ErrorDescarga::Disco`] si no se puede leer; [`ErrorDescarga::HuellaDistinta`] si no
/// coincide (el fichero no se toca).
pub fn verificar_huella(ruta: &Path, esperada: Option<&Huella>) -> Result<(), ErrorDescarga> {
    let Some(esperada) = esperada else {
        return Ok(());
    };
    let obtenida = Huella::de_fichero(ruta).map_err(disco(ruta))?;
    if &obtenida == esperada {
        Ok(())
    } else {
        Err(ErrorDescarga::HuellaDistinta {
            esperada: *esperada,
            obtenida,
        })
    }
}

/// Deja el fichero en `destino`, descargándolo de `url` si falta.
///
/// `huella` es la SHA-256 esperada, si quien llama la conoce. Un `destino` ya presente se da por
/// bueno SIN comprobarla (el modelo de embeddings no tiene huella fija, D-251): quien quiera
/// reconfirmarlo llama a [`verificar_huella`] antes. `aviso` recibe el progreso al empezar, cada
/// MiB y al acabar.
///
/// `tope` es el tamaño máximo del fichero completo, si quien llama lo sabe (el ejecutable lo toma
/// del manifiesto firmado; el modelo no tiene tamaño fijo y pasa `None`). Superarlo, o traer ya un
/// parcial mayor, BORRA el parcial: reanudar sobre él repetiría el exceso y, si lo que lo causó es
/// un canal hostil, un parcial que llena el disco no puede conservarse.
///
/// # Errors
/// [`ErrorDescarga`]: red (el parcial se conserva para reanudar, salvo [`ErrorHttp::DescargaDemasiadoGrande`]),
/// disco o huella distinta.
pub fn asegurar_fichero(
    destino: &Path,
    url: &str,
    huella: Option<&Huella>,
    aviso: &mut dyn FnMut(Progreso),
    opciones: &Opciones,
    tope: Option<u64>,
) -> Result<Resultado, ErrorDescarga> {
    if esta_presente(destino) {
        return Ok(Resultado::YaPresente);
    }
    if let Some(dir) = destino.parent() {
        fs::create_dir_all(dir).map_err(disco(dir))?;
    }
    let parcial = ruta_parcial(destino);
    let reanudados = fs::metadata(&parcial).map(|m| m.len()).unwrap_or(0);
    if let Some(tope) = tope.filter(|t| reanudados > *t) {
        let _ = fs::remove_file(&parcial);
        return Err(ErrorDescarga::Red(ErrorHttp::DescargaDemasiadoGrande {
            tope,
        }));
    }
    let peticion =
        Peticion::get(Url::leer(url).map_err(|e| ErrorDescarga::Red(ErrorHttp::Url(e)))?)
            .map_err(ErrorDescarga::Red)?;
    let mut fichero = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&parcial)
        .map_err(disco(&parcial))?;
    if let Err(e) = descargar(&peticion, reanudados, &mut fichero, aviso, opciones, tope) {
        // Un parcial vacío (404, sin red) no sirve para reanudar y solo ensucia la carpeta; uno con
        // bytes se conserva a propósito, salvo si superó el tope: ese no se reanuda nunca.
        if fichero.metadata().is_ok_and(|m| m.len() == 0)
            || matches!(e, ErrorHttp::DescargaDemasiadoGrande { .. })
        {
            drop(fichero);
            let _ = fs::remove_file(&parcial);
        }
        return Err(ErrorDescarga::Red(e));
    }
    fichero.sync_all().map_err(disco(&parcial))?;
    drop(fichero);
    if let Err(e) = verificar_huella(&parcial, huella) {
        // Un parcial corrupto no se reanuda: reanudar sobre él repetiría el fallo siempre.
        if matches!(e, ErrorDescarga::HuellaDistinta { .. }) {
            let _ = fs::remove_file(&parcial);
        }
        return Err(e);
    }
    let bytes = fs::metadata(&parcial).map_err(disco(&parcial))?.len();
    renombrar_duradero(&parcial, destino).map_err(disco(destino))?;
    Ok(Resultado::Descargado { bytes, reanudados })
}

#[cfg(test)]
pub(crate) mod pruebas;
