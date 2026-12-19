//! Dónde está la instalación vista desde una orden de consola: su raíz, su carpeta de datos y su
//! `.env`. Dueño único de esa regla para las órdenes que escriben ficheros de la instalación
//! (`medir-anclajes`, `cambiar-embebedor`): ninguna recalcula rutas por su cuenta.
//!
//! La raíz se deduce de [`Entorno::dir_datos`] (`<raíz>/data`) y no de un campo propio porque ese
//! gancho ya es el que sustituyen las pruebas para aislarse de la instalación real: con él, una
//! prueba que apunta a una carpeta temporal protege también el `.env` y los modelos.
//!
//! Puerta pública: [`Instalacion`].

use crate::almacen::consola::Entorno;
use crate::config::Config;
use crate::error::ErrorConfig;
use crate::rutas::Rutas;
use std::path::{Path, PathBuf};

/// La instalación sobre la que opera una orden.
#[derive(Debug, Clone)]
pub struct Instalacion {
    raiz: PathBuf,
}

impl Instalacion {
    /// La instalación del entorno, o `None` si no se localiza (ejecutable suelto sin repositorio
    /// al lado): quien llama dice entonces que no sabe dónde escribir en vez de escribir en la
    /// carpeta actual.
    pub fn del_entorno(entorno: &Entorno<'_>) -> Option<Instalacion> {
        let datos = (entorno.dir_datos)()?;
        Some(Instalacion {
            raiz: datos.parent()?.to_path_buf(),
        })
    }

    /// La instalación con esa raíz (la usan el cableado de producción y las pruebas).
    pub fn de_raiz(raiz: &Path) -> Instalacion {
        Instalacion {
            raiz: raiz.to_path_buf(),
        }
    }

    /// La instalación de este ejecutable (la raíz que localiza [`Rutas::detectar`]), o `None` si no se
    /// encuentra. Es la fuente que usa el cableado de producción antes de que exista un [`Entorno`].
    pub fn detectar() -> Option<Instalacion> {
        Some(Instalacion::de_raiz(Rutas::detectar().ok()?.raiz()))
    }

    /// Raíz de la instalación.
    pub fn raiz(&self) -> &Path {
        &self.raiz
    }

    /// Carpeta de datos (`<raíz>/data`): anclajes, modelos y la base por defecto.
    pub fn datos(&self) -> PathBuf {
        crate::rutas::datos_de(&self.raiz)
    }

    /// El `.env` de la instalación (puede no existir).
    pub fn archivo_env(&self) -> PathBuf {
        Rutas::desde_raiz(&self.raiz).archivo_env()
    }

    /// `base` con el `.env` de la instalación cargado SIN pisar lo ya definido (el `loadEnv` de
    /// Node): una orden respeta el backend que fijó el usuario en su `.env`, igual que el servidor.
    ///
    /// # Errors
    /// Si el `.env` existe y no se puede leer; un `.env` ausente no es error.
    pub fn config_con_env(&self, base: &Config) -> Result<Config, ErrorConfig> {
        let mut c = base.clone();
        c.cargar_env(&self.archivo_env())?;
        Ok(c)
    }
}

/// La configuración de consola: `base` (el entorno del proceso) con el `.env` de la instalación
/// cargado, como lo hace el demonio. Dueño único de esa regla para toda orden de consola.
///
/// Causa raíz que evita: las órdenes leían solo el entorno del proceso, así que un ajuste que vive
/// únicamente en el `.env` (dispositivo del reranker, modelo del embebedor, parámetros del recall)
/// lo veía el demonio y no la consola: `doctor` describía un motor distinto del que corre y
/// `almacen`, `importar` o `buscar` trabajaban con otra configuración. El entorno del proceso manda
/// sobre el `.env`; un `.env` ausente no cambia nada y uno ilegible se avisa por `err` y se sigue.
pub fn config_de_consola(
    base: Config,
    instalacion: Option<&Instalacion>,
    err: &mut dyn std::io::Write,
) -> Config {
    let Some(instalacion) = instalacion else {
        return base;
    };
    instalacion.config_con_env(&base).unwrap_or_else(|e| {
        let _ = writeln!(err, "aviso: {e}");
        base
    })
}

/// [`config_de_consola`] con el cableado de PRODUCCIÓN: el entorno del proceso, la instalación de
/// este ejecutable ([`Instalacion::detectar`]) y los avisos por la salida de error. Dueño único de
/// ese cableado: toda orden de consola que corre en el proceso real se lo pide (el porqué de cargar
/// el `.env`, en [`config_de_consola`]); las pruebas, que necesitan otra instalación o otra salida,
/// llaman a [`config_de_consola`] con las suyas.
pub fn config_de_consola_del_proceso() -> Config {
    config_de_consola(
        Config::desde_proceso(),
        Instalacion::detectar().as_ref(),
        &mut std::io::stderr(),
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_raiz_es_la_carpeta_que_contiene_data() {
        let i = Instalacion {
            raiz: PathBuf::from("/a/b"),
        };
        assert_eq!(i.datos(), Path::new("/a/b").join("data"));
        assert_eq!(i.archivo_env(), Path::new("/a/b").join(".env"));
    }

    #[test]
    fn un_env_ausente_no_es_error_y_no_pisa_el_entorno() {
        let carpeta = std::env::temp_dir().join(format!("engram-inst-{}", std::process::id()));
        std::fs::create_dir_all(&carpeta).unwrap();
        std::fs::write(carpeta.join(".env"), "A=fichero\nB=nuevo\n").unwrap();
        let i = Instalacion {
            raiz: carpeta.clone(),
        };
        let base = Config::desde_pares([("A", "proceso")]);
        let c = i.config_con_env(&base).unwrap();
        assert_eq!(c.texto("A"), Some("proceso"));
        assert_eq!(c.texto("B"), Some("nuevo"));
        std::fs::remove_file(carpeta.join(".env")).unwrap();
        assert!(i.config_con_env(&base).is_ok());
        std::fs::remove_dir(&carpeta).unwrap();
    }

    /// Causa raíz: la consola ignoraba el `.env`. Un ajuste solo del `.env` (aquí el modelo del
    /// embebedor) llega a la configuración de consola, el proceso manda sobre el `.env` y sin
    /// `.env` o sin instalación no cambia nada.
    #[test]
    fn la_config_de_consola_ve_el_env_y_el_proceso_manda() {
        let carpeta =
            std::env::temp_dir().join(format!("engram-cfg-consola-{}", std::process::id()));
        std::fs::create_dir_all(&carpeta).unwrap();
        let i = Instalacion::de_raiz(&carpeta);
        let mut err = Vec::new();
        let vacia = || Config::desde_pares::<[(&str, &str); 0], &str, &str>([]);
        let sin = config_de_consola(vacia(), Some(&i), &mut err);
        assert_eq!(sin.texto("ENGRAM_QWEN_GGUF"), None);
        std::fs::write(carpeta.join(".env"), "ENGRAM_QWEN_GGUF=del-env.gguf\n").unwrap();
        let con = config_de_consola(vacia(), Some(&i), &mut err);
        assert_eq!(con.texto("ENGRAM_QWEN_GGUF"), Some("del-env.gguf"));
        let proceso = Config::desde_pares([("ENGRAM_QWEN_GGUF", "del-proceso.gguf")]);
        let manda = config_de_consola(proceso, Some(&i), &mut err);
        assert_eq!(manda.texto("ENGRAM_QWEN_GGUF"), Some("del-proceso.gguf"));
        let sin_instalacion = config_de_consola(vacia(), None, &mut err);
        assert_eq!(sin_instalacion.texto("ENGRAM_QWEN_GGUF"), None);
        assert!(err.is_empty());
        std::fs::remove_dir_all(&carpeta).unwrap();
    }
}
