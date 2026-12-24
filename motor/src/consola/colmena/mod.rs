//! `engram colmena <orden>`: las órdenes de consola de la Colmena (porte de `bin/hive.js`), todas
//! sobre el puente alojado en el demonio.
//!
//! - `unir`: alta del nodo con una clave del panel (`join`).
//! - `salir`: baja local (`leave`).
//! - `quien`: identidad pública y estado del carnet (`whoami`).
//! - `preguntar`: pregunta a la Colmena por el enlace del demonio (`ask`).
//! - `compartir`: `compartir <id>…` y `ocultar <id>…` (`share`/`unshare`); las únicas que valen
//!   con la Colmena apagada, para poder ocultar ANTES de entrar en una.
//!
//! Quién es dueño de qué: la identidad es de `colmena::identidad` y su alta/baja las ejecuta ESTE
//! proceso (funcionan con el demonio parado y los secretos no cruzan la tubería); el nodo
//! conectado es del enlace del demonio, así que preguntar y avalar le piden el trabajo por
//! métodos propios (`admin.colmena.*`) y NUNCA abren un segundo nodo con la misma identidad.
//!
//! Retiradas respecto a Node, a propósito: `listen` (el enlace del demonio ya es el
//! respondedor 24/7) y el legado `login`/`logout` de Google (el enlace de Rust solo admite el
//! carnet del alta).
//!
//! Códigos de salida: 0 hecho, 1 fallo, 2 error de uso.
//!
//! Puerta pública: [`ejecutar`] y [`ejecutar_proceso`].

mod compartir;
pub mod mundo;
mod preguntar;
mod quien;
mod salir;
mod unir;

use std::io::Write;
use std::path::PathBuf;

use self::compartir::Destino;
pub use self::mundo::{ClienteDelDemonio, FalloDelDemonio, Mundo, PuertaDelDemonio};
use crate::almacen::estadisticas::{conteo_de_compartidas, Compartidas};
use crate::almacen::ModoAlmacen;
use crate::argumentos::Gramatica;
use crate::colmena::colmena_activada;
use crate::compat_js::ZonaHoraria;
use crate::config::Config;
use crate::instalador::orden_en_path::orden_de_este_ejecutable;
use crate::rutas::Rutas;

/// Declaración de `engram colmena`: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "colmena",
    "la Colmena federada (alta del nodo, identidad, preguntas y compartir Sparks)",
)
.con_detalle(
    "Sobre el enlace del demonio. Requiere ENGRAM_HIVE=1, salvo `compartir` y `ocultar`. La Colmena la
sirve el demonio: tras `unir` o `salir` se le avisa solo si está en marcha.
Los Sparks nacen compartidos si estás en una Colmena: `ocultar` los retira y `compartir` los devuelve.",
)
.con_subordenes(&[
    &unir::GRAMATICA,
    &salir::GRAMATICA,
    &quien::GRAMATICA,
    &preguntar::GRAMATICA,
    &compartir::COMPARTIR,
    &compartir::OCULTAR,
]);

/// Ejecuta la orden con `args` (lo que sigue a `colmena`).
pub fn ejecutar(
    args: &[String],
    mundo: &Mundo<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    // La lectura va ANTES del gate: la ayuda y un uso erróneo no deben depender del entorno.
    let l = match GRAMATICA.leer(args, out, err) {
        Ok(l) => l,
        Err(codigo) => return codigo,
    };
    // DIFERENCIA DELIBERADA CON NODE: marcar qué se comparte no toca la red y vale con la Colmena
    // apagada. Si exigiera encenderla, solo se podría ocultar un Spark cuando ya se está sirviendo.
    match l.suborden() {
        Some("compartir") => {
            return compartir::ejecutar(Destino::Compartir, &l, mundo, out, err);
        }
        Some("ocultar") => return compartir::ejecutar(Destino::Ocultar, &l, mundo, out, err),
        _ => {}
    }
    if !colmena_activada(mundo.config) {
        let _ = writeln!(
            err,
            "[hive] la colmena está desactivada. Actívala con ENGRAM_HIVE=1 en el .env del proyecto."
        );
        return 1;
    }
    match l.suborden() {
        Some("unir") => unir::ejecutar(&l, mundo, out, err),
        Some("salir") => salir::ejecutar(mundo, out, err),
        Some("quien") => quien::ejecutar(mundo, out, err),
        Some("preguntar") => preguntar::ejecutar(&l, mundo, out, err),
        otra => GRAMATICA.rechazar(err, &format!("suborden sin implementar: {otra:?}")),
    }
}

/// Cuántos Sparks se ofrecen, leído de la base en solo lectura: el alta tiene que poder decirlo con
/// el demonio parado. Sin base todavía no hay nada que ofrecer.
///
/// # Errors
/// El motivo, ya en texto, si la base no se puede leer.
pub fn contar_compartidas(
    ruta_bd: &std::path::Path,
    config: &Config,
) -> Result<Compartidas, String> {
    if !ruta_bd.exists() {
        return Ok(Compartidas {
            total: 0,
            team: 0,
            private: 0,
        });
    }
    let (mut almacen, _) = crate::almacen::consola::abrir_con(
        ruta_bd,
        ModoAlmacen::SoloLectura,
        crate::compat_js::ahora_ms,
        config,
    )
    .map_err(|e| e.to_string())?;
    almacen
        .leer(conteo_de_compartidas)
        .map_err(|e| e.mensaje_cliente())
}

/// Punto de entrada del ejecutable: el mundo real y los flujos del proceso.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    let rutas = match Rutas::detectar() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("[hive] no se pudo localizar la instalación: {e}");
            return 1;
        }
    };
    let mut config = Config::desde_proceso();
    if let Err(e) = config.cargar_env(&rutas.archivo_env()) {
        eprintln!("[hive] no se pudo leer el .env: {e}");
        return 1;
    }
    let ruta_bd: PathBuf = rutas.base_de(&config);
    let demonio = ClienteDelDemonio {
        ruta_bd: &ruta_bd,
        config: &config,
    };
    let mundo = Mundo {
        config: &config,
        ruta_identidad: rutas.identidad_colmena(),
        ahora_ms: crate::compat_js::ahora_ms,
        zona: ZonaHoraria::Sistema,
        dispositivo: config
            .definida("COMPUTERNAME")
            .or_else(|| config.definida("HOSTNAME"))
            .map(str::to_owned),
        demonio: &demonio,
        compartidas: &|| contar_compartidas(&ruta_bd, &config),
        orden: &orden_de_este_ejecutable,
    };
    ejecutar(args, &mundo, &mut std::io::stdout(), &mut std::io::stderr())
}

#[cfg(test)]
mod pruebas;
