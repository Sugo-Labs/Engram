//! Del proceso en marcha a un servicio listo para usar: raíz de instalación, orden que lanza el
//! supervisor, directorio personal, base de datos y el sistema real. Es lo único del servicio que
//! lee el entorno; los artefactos y las operaciones reciben ya el resultado.
//!
//! Como `bin/service.js`, NO carga el `.env` de la raíz: la ruta de la base sale solo del entorno
//! del proceso (`MCP_MEMORY_DB`), así que `status` mira el demonio de la base por defecto aunque el
//! `.env` fije otra (rareza R-29 de la especificación, replicada).
//!
//! Puerta pública: [`construir`], [`construir_para`], [`montaje_para`], [`orden_del_producto`],
//! [`sanear_entrada_huerfana`].

use super::consola::Montaje;
use super::contrato::{crear, PlataformaServicio, Servicio};
use super::definicion::{Definicion, OrdenLanzada};
use super::mensaje::Emisor;
use super::sistema_real::SistemaReal;
use crate::config::Config;
use crate::error::ErrorServicio;
use crate::rutas::{directorio_personal, Rutas};
use crate::tuberia::extremo::ruta_registro;
use crate::tuberia::ContextoRutas;
use std::path::Path;

/// La ruta como texto UTF-8 para escribirla en un artefacto de arranque.
///
/// Causa raíz (M7-18): `to_string_lossy` cambiaba los bytes inválidos por `U+FFFD` y la unidad, el
/// plist o el lanzador quedaban apuntando a una ruta que no existe. Se rechaza antes de escribir
/// nada; único dueño de la conversión del servicio.
fn texto_de_ruta(ruta: &Path) -> Result<&str, ErrorServicio> {
    ruta.to_str().ok_or_else(|| ErrorServicio::RutaNoUtf8 {
        ruta: ruta.to_string_lossy().into_owned(),
    })
}

/// La orden que el servicio registra: la del demonio que decide `Rutas::demonio` para `raiz` (el
/// MISMO que auto-arranca el cliente): el ejecutable de Rust de su `bin/` con `demonio`, en ruta
/// absoluta porque el supervisor no hereda el PATH de la sesión. No pide nada del PATH.
///
/// # Errors
///
/// [`ErrorServicio::RutaNoUtf8`] si la ruta del ejecutable no es texto válido.
pub fn orden_del_producto(raiz: &str) -> Result<OrdenLanzada, ErrorServicio> {
    let demonio = Rutas::desde_raiz(raiz).demonio();
    Ok(OrdenLanzada::demonio_de_rust(texto_de_ruta(
        &demonio.ejecutable,
    )?))
}

/// Construye el servicio del sistema en el que se corre y el [`SistemaReal`] con el que se aplica.
///
/// # Errors
///
/// [`ErrorServicio`] si la plataforma no está soportada, falta el directorio personal en Linux o
/// macOS, o una ruta no es UTF-8.
pub fn construir() -> Result<(Box<dyn Servicio>, SistemaReal), ErrorServicio> {
    let rutas = Rutas::detectar().map_err(|e| ErrorServicio::SinRaiz(e.to_string()))?;
    construir_para(rutas.raiz(), Config::desde_proceso())
}

/// Como [`construir`] pero para una raíz YA conocida y con la configuración que se le pase: es la
/// puerta del relevo, que registra el arranque de la instalación que acaba de crear mientras
/// corre desde otra. Único dueño de cómo se monta una [`Definicion`] (el resto la pide aquí).
///
/// # Errors
///
/// Los de [`construir`].
pub fn construir_para(
    raiz: &Path,
    config: Config,
) -> Result<(Box<dyn Servicio>, SistemaReal), ErrorServicio> {
    let plataforma = PlataformaServicio::del_sistema()?;
    let rutas = Rutas::desde_raiz(raiz);
    let raiz = texto_de_ruta(rutas.raiz())?.to_string();
    let ruta_bd = rutas.ruta_bd(config.texto("MCP_MEMORY_DB"));
    let ctx = ContextoRutas::del_proceso();
    let log_demonio = texto_de_ruta(&ruta_registro(&ctx, texto_de_ruta(&ruta_bd)?))?.to_string();
    let definicion = Definicion {
        orden: orden_del_producto(&raiz)?,
        raiz,
        home: directorio_personal(&config),
        xdg_config: config
            .texto("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(str::to_string),
        log_demonio,
    };
    let sistema = SistemaReal::nuevo(rutas.raiz().to_path_buf(), ruta_bd, config);
    Ok((crear(plataforma, definicion)?, sistema))
}

/// El servicio y su sistema de la instalación `raiz`, con la configuración del proceso; `None` si el
/// sistema no tiene servicio de usuario o falta el directorio personal. Es la puerta de quien tiene
/// que mirar o tocar el arranque de una instalación concreta (el relevo y la desinstalación) y la
/// prueba la sustituye por un doble.
pub fn montaje_para(raiz: &Path) -> Option<Montaje> {
    let (servicio, sistema) = construir_para(raiz, Config::desde_proceso()).ok()?;
    Some((servicio, Box::new(sistema)))
}

/// Autorreparación de la entrada de arranque de la instalación `raiz` (ver
/// [`Servicio::sanear_entrada_huerfana`]). ÚNICA puerta para quien la pide (demonio, instalador y
/// actualizador): ninguno lee el registro ni decide qué es una entrada rota, solo llaman aquí y
/// cuentan lo que `emitir` diga. Es de mejor esfuerzo: el llamador registra el error y sigue.
///
/// # Errors
///
/// Los de [`construir_para`] y los de [`Servicio::sanear_entrada_huerfana`].
pub fn sanear_entrada_huerfana(raiz: &Path, emitir: Emisor<'_>) -> Result<(), ErrorServicio> {
    let (servicio, sistema) = construir_para(raiz, Config::desde_proceso())?;
    servicio.sanear_entrada_huerfana(&sistema, emitir)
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

    /// La orden es el ejecutable de Rust de `bin/` con `demonio`, con repositorio o sin él (D-722).
    #[test]
    fn la_orden_es_el_ejecutable_de_rust_con_repositorio_o_sin_el() {
        let exe = if cfg!(windows) {
            "engram.exe"
        } else {
            "engram"
        };
        for (nombre, repositorio) in [("orden-5", false), ("orden-repo", true)] {
            let raiz = raiz_5(nombre);
            if repositorio {
                std::fs::write(raiz.join("package.json"), "{\"name\":\"sugo-labs-engram\"}")
                    .unwrap();
            }
            let orden = orden_del_producto(&raiz.to_string_lossy()).unwrap();
            let elementos: Vec<&str> = orden.elementos().collect();
            let ejecutable = raiz.join("bin").join(exe);
            assert_eq!(
                elementos,
                [ejecutable.to_string_lossy().as_ref(), "demonio"]
            );
            std::fs::remove_dir_all(&raiz).unwrap();
        }
    }
}
