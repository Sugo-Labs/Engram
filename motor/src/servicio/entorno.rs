//! Del proceso en marcha a la entrada de arranque de una instalación, lista para mirar: raíz,
//! directorio personal, base de datos y el sistema real. Es lo único del servicio que lee el entorno
//! y el `.env`.
//!
//! Puerta pública: [`construir`], [`construir_para`], [`montaje_para`],
//! [`quitar_al_arrancar_el_demonio`].

use super::consola::Montaje;
use super::contrato::{crear, EntradaDeArranque, PlataformaServicio};
use super::definicion::Definicion;
use super::mando::puerta_de_pruebas;
use super::mensaje::Emisor;
use super::sistema_real::SistemaReal;
use crate::config::Config;
use crate::error::ErrorServicio;
use crate::rutas::{directorio_personal, Rutas};
use crate::tuberia::extremo::ruta_registro;
use crate::tuberia::ContextoRutas;
use std::path::Path;

/// La ruta como texto UTF-8 para compararla con la que cita una entrada de arranque.
///
/// `to_string_lossy` cambiaría los bytes inválidos por `U+FFFD` y la comparación mentiría. Único
/// dueño de la conversión del servicio.
fn texto_de_ruta(ruta: &Path) -> Result<&str, ErrorServicio> {
    ruta.to_str().ok_or_else(|| ErrorServicio::RutaNoUtf8 {
        ruta: ruta.to_string_lossy().into_owned(),
    })
}

/// Construye la entrada de arranque del sistema en el que se corre y el [`SistemaReal`] con el que
/// se la mira.
///
/// # Errors
///
/// [`ErrorServicio`] si la plataforma no está soportada, falta el directorio personal en Linux o
/// macOS, o una ruta no es UTF-8.
pub fn construir() -> Result<(Box<dyn EntradaDeArranque>, SistemaReal), ErrorServicio> {
    let rutas = Rutas::detectar().map_err(|e| ErrorServicio::SinRaiz(e.to_string()))?;
    construir_para(rutas.raiz(), Config::desde_proceso())
}

/// Como [`construir`] pero para una raíz YA conocida y con la configuración que se le pase. Único
/// dueño de cómo se monta una [`Definicion`] (el resto la pide aquí).
///
/// # Errors
///
/// Los de [`construir`].
pub fn construir_para(
    raiz: &Path,
    config: Config,
) -> Result<(Box<dyn EntradaDeArranque>, SistemaReal), ErrorServicio> {
    let plataforma = PlataformaServicio::del_sistema()?;
    let rutas = Rutas::desde_raiz(raiz);
    let raiz = texto_de_ruta(rutas.raiz())?.to_string();
    let ruta_bd = rutas.base_con_env(&config);
    let ctx = ContextoRutas::del_proceso();
    let log_demonio = texto_de_ruta(&ruta_registro(&ctx, texto_de_ruta(&ruta_bd)?))?.to_string();
    let definicion = Definicion {
        raiz,
        home: directorio_personal(&config),
        xdg_config: config
            .texto("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(str::to_string),
        log_demonio,
    };
    let sistema = SistemaReal::nuevo(rutas.raiz().to_path_buf(), ruta_bd, config);
    let entrada = crear(plataforma, definicion)?;
    Ok((entrada, sistema))
}

/// La entrada de arranque y el sistema de la instalación `raiz`, con la configuración del proceso;
/// `None` si el sistema no tiene entradas de arranque o falta el directorio personal. Es la puerta de
/// quien mira o toca la de una instalación concreta (el relevo y la desinstalación) y la prueba la
/// sustituye por un doble.
pub fn montaje_para(raiz: &Path) -> Option<Montaje> {
    let (entrada, sistema) = construir_para(raiz, Config::desde_proceso()).ok()?;
    Some((entrada, Box::new(sistema)))
}

/// Quita la entrada de arranque propia de `raiz` al arrancar el demonio. Solo donde el sistema no lo
/// supervisa (Windows): en Linux y macOS quitarla mataría al propio demonio.
///
/// # Errors
///
/// Los de [`construir_para`] y los de [`EntradaDeArranque::retirar_obsoleta`].
pub fn quitar_al_arrancar_el_demonio(raiz: &Path, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
    let config = Config::desde_proceso();
    if puerta_de_pruebas(&config).is_some() {
        return Ok(());
    }
    let (entrada, sistema) = construir_para(raiz, config)?;
    if !entrada.supervisa() {
        entrada.retirar_obsoleta(&sistema, emitir)?;
    }
    Ok(())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Fabrica una raíz 5.0 (solo marcador, sin repositorio ni `node`) y devuelve su ruta.
    fn raiz_5(nombre: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("engram-motor-{nombre}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        crate::rutas::instalacion::marcar(&d).unwrap();
        d
    }

    /// La base que fija el `.env` de la raíz es la que se mira: el demonio que sirve esa base es el
    /// que hay que parar, arrancar y consultar.
    #[test]
    fn respeta_la_base_del_env_de_la_instalacion() {
        let raiz = raiz_5("base-env");
        let base = raiz.join("otra").join("base.db");
        std::fs::write(
            raiz.join(".env"),
            format!("MCP_MEMORY_DB={}\n", base.display()),
        )
        .unwrap();
        // Fuera de Windows la entrada de arranque vive en la carpeta personal: sin ella no se construye.
        let personal = raiz.to_string_lossy();
        let config = Config::desde_pares([("HOME", personal.as_ref())]);
        let (entrada, _) = construir_para(&raiz, config).unwrap();
        let ctx = ContextoRutas::del_proceso();
        let esperado = ruta_registro(&ctx, &base.to_string_lossy());
        assert_eq!(
            Path::new(&entrada.definicion().log_demonio),
            esperado.as_path()
        );
        std::fs::remove_dir_all(&raiz).unwrap();
    }
}
