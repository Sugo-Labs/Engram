//! La instalación sobre la que trabaja el flujo y sus precondiciones, que se comprueban SIN tocar
//! nada (especificación 3.4, paso 1): si alguna falla, la orden termina con código 3.
//!
//! Qué se exige y por qué:
//! - Raíz de una INSTALACIÓN (marcador junto a `bin/`, de [`crate::rutas::instalacion`]) y no un
//!   clon de desarrollo: un repositorio se actualiza con git, y sustituir su ejecutable dejaría el
//!   código y el binario desparejados. Esta misma regla impide que unas pruebas lanzadas desde el
//!   repositorio toquen una instalación ajena.
//! - Para actualizar o volver, el ejecutable en marcha ES `bin/engram` (o idéntico por huella): el
//!   que decide «la instalada es la X» tiene que ser el que se sustituye. Para recuperar basta con
//!   estar dentro de `bin/` (un `engram-anterior-*` cuando falta `bin/engram`).
//! - `bin/` admite escritura: descubrirlo después de parar el demonio dejaría al usuario sin
//!   servicio para nada. La escritura en `data/` la demuestra el cerrojo, que se crea ahí.
//!
//! El espacio libre en disco NO se mide: la biblioteca estándar no lo expone y no se usa código
//! inseguro para ello. No hace falta para la garantía: cada escritura (descarga, copia previa,
//! diario) es atómica y su fallo deja el ejecutable y la base como estaban.
//!
//! Puerta pública: [`Instalacion`].

use super::Modo;
use crate::actualizador::diario;
use crate::actualizador::intercambio::Bin;
use crate::actualizador::objetivo::Objetivo;
use crate::actualizador::version::Version;
use crate::almacen::esquema::VERSION_MAXIMA;
use crate::carpeta_privada::Ambito;
use crate::cifra::Huella;
use crate::config::Config;
use crate::rutas::Rutas;
use std::path::{Path, PathBuf};

/// Dónde está cada cosa de la instalación y qué ejecutable corre. Datos planos: los construye
/// [`Instalacion::del_proceso`] (producción) o la prueba que fabrica una instalación temporal.
#[derive(Debug, Clone)]
pub struct Instalacion {
    /// Raíz de la instalación.
    pub raiz: PathBuf,
    /// Su `bin/` y el nombre de `bin/engram[.exe]`.
    pub bin: Bin,
    /// Su `data/` (diario, cerrojo, caché).
    pub datos: PathBuf,
    /// La base de datos, en ruta absoluta (la copia previa se anota con ella).
    pub base: PathBuf,
    /// La caché de la comprobación de versión.
    pub cache: PathBuf,
    /// El ejecutable que está corriendo esta orden.
    pub en_marcha: PathBuf,
    /// Su versión.
    pub actual: Version,
    /// Esquema máximo de base que abre el ejecutable en marcha.
    pub esquema_max: u32,
    /// La plataforma para la que se pide el ejecutable (`None` si no hay releases para ella).
    pub objetivo: Option<Objetivo>,
}

impl Instalacion {
    /// La instalación del proceso en marcha: la raíz sale de DÓNDE está el ejecutable (como toda
    /// orden de la 5.0), la base de la regla única de [`Rutas::base_de_la_instalacion`].
    ///
    /// # Errors
    /// El motivo legible si el ejecutable no está dentro del `bin/` de una instalación, si la raíz
    /// es un clon de desarrollo o si no se sabe la base o la versión propia.
    pub fn del_proceso(config: &Config) -> Result<Instalacion, String> {
        let en_marcha = std::env::current_exe()
            .map_err(|e| format!("no se sabe dónde está este ejecutable: {e}"))?;
        let carpeta = en_marcha
            .parent()
            .ok_or("este ejecutable no está dentro de una carpeta")?;
        let rutas = Rutas::desde_ubicacion(carpeta).map_err(|e| e.to_string())?;
        if rutas.es_repositorio() {
            return Err(format!(
                "{} es un clon de desarrollo: se actualiza con git, no con `engram actualizar`",
                rutas.raiz().display()
            ));
        }
        let bin = Bin::de_ejecutable(
            &rutas
                .raiz()
                .join("bin")
                .join(format!("engram{}", std::env::consts::EXE_SUFFIX)),
        )
        .map_err(|e| e.to_string())?;
        let base = Rutas::base_de_la_instalacion(config).map_err(|e| e.to_string())?;
        let base = std::path::absolute(&base)
            .map_err(|e| format!("ruta de la base {}: {e}", base.display()))?;
        Ok(Instalacion {
            raiz: rutas.raiz().to_path_buf(),
            datos: rutas.datos(),
            cache: rutas.cache_de_actualizacion(),
            bin,
            base,
            en_marcha,
            actual: Version::del_ejecutable().map_err(|e| e.to_string())?,
            esquema_max: VERSION_MAXIMA,
            objetivo: Objetivo::actual(),
        })
    }

    /// Los sitios que tienen que ser solo del usuario ([`crate::carpeta_privada`]).
    pub fn ambito_privado(&self) -> Ambito {
        Ambito::de_la_instalacion(&self.raiz).con_base(&self.base)
    }

    /// Ruta del diario de la instalación.
    pub fn ruta_diario(&self) -> PathBuf {
        diario::ruta_en(&self.datos)
    }

    /// Las precondiciones de `modo`, sin tocar nada salvo el fichero de sonda de `bin/` (que se
    /// borra en el acto o queda como basura).
    ///
    /// # Errors
    /// El motivo legible de la primera que no se cumple.
    pub(crate) fn comprobar(&self, modo: Modo) -> Result<(), String> {
        if !rutas_iguales(self.bin.carpeta(), &self.raiz.join("bin")) {
            return Err(format!(
                "{} no es la carpeta bin de la instalación {}",
                self.bin.carpeta().display(),
                self.raiz.display()
            ));
        }
        let dentro = self
            .en_marcha
            .parent()
            .is_some_and(|c| rutas_iguales(c, self.bin.carpeta()));
        if !dentro {
            return Err(format!(
                "este ejecutable ({}) no está en {}: lánzalo desde la instalación",
                self.en_marcha.display(),
                self.bin.carpeta().display()
            ));
        }
        match modo {
            Modo::Actualizar(_) | Modo::Volver { .. } => self.exigir_instalado()?,
            Modo::Recuperar => {}
        }
        self.bin.comprobar_escritura().map_err(|e| {
            format!(
                "no se puede escribir en {}: {e}",
                self.bin.carpeta().display()
            )
        })
    }

    /// El ejecutable en marcha es `bin/engram`, por ruta o por contenido.
    fn exigir_instalado(&self) -> Result<(), String> {
        let instalado = self.bin.ejecutable();
        if rutas_iguales(&self.en_marcha, instalado) {
            return Ok(());
        }
        let huella = |r: &Path| Huella::de_fichero(r).ok();
        match (huella(&self.en_marcha), huella(instalado)) {
            (Some(a), Some(b)) if a == b => Ok(()),
            _ => Err(format!(
                "este ejecutable no es el instalado ({}): actualiza lanzando ese, o usa \
                 `actualizar --recuperar` si falta",
                instalado.display()
            )),
        }
    }
}

/// ¿Son la misma ruta? Se comparan las canónicas cuando existen (mayúsculas en Windows, enlaces)
/// y, si no, las rutas tal cual.
fn rutas_iguales(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}
