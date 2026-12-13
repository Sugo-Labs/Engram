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
}
