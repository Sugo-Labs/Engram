//! Órdenes de MEDICIÓN DEL CANARIO: lo que el dueño usa para juzgar el motor con su propio uso
//! (porte de `bin/analyze-hook-log.js`, `bin/autodepth-tune.js`, `bin/demand-probe.js` y
//! `bin/pulse.js`). El canario es el registro JSONL que escriben los hooks y las herramientas
//! (`crate::hooks::canario`, dueño de su formato); aquí se lee, se agrega y se pinta.
//!
//! Un módulo por responsabilidad, planos y sin capas intermedias:
//!
//! - [`registro`]: lectura tolerante del JSONL y accesores de campo.
//! - [`concentracion`], [`profundidad`], [`compactaciones`], [`grafo`], [`bucle`]: agregados puros.
//! - [`informe`]: las dos presentaciones (texto y JSON) del informe de `canario`.
//! - [`orden_canario`], [`orden_afinar`], [`orden_demanda`], [`orden_pulso`]: una orden cada una
//!   (cada una declara su `GRAMATICA` ante `crate::argumentos`, dueño de la lectura de argumentos y
//!   de la ayuda; aquí queda el flujo y los códigos de salida). Las cáscaras de `engram/` solo las
//!   llaman.
//!
//! Qué dueños se piden y no se repiten: el afinador de la profundidad es
//! `recall::regulador_profundidad`, la sonda léxica y el recorrido de turnos son de
//! `hooks::{sonda, turno}` (y el lote, `hooks::demanda`), el juez de experimentos es
//! `recall::juez` y todo el SQL es del almacén (`almacen::{telemetria, experimentos, meta}`).
//!
//! Códigos de salida comunes: 0 hecho, 1 falló la lectura o no hay con qué medir, 2 error de uso,
//! 3 la base no existe (ninguna orden la crea: un `--db` mal escrito daría por buena la orden).
//!
//! La telemetría FEDERADA (exportar, fusionar, consentir) está retirada por decisión del dueño y
//! no se porta: de `src/telemetry.js` solo se trae la LECTURA local del canario.
//!
//! Puerta pública: [`Entorno`], [`Orden`], [`ejecutar_proceso`] y los módulos de las órdenes.

pub mod bucle;
pub mod compactaciones;
pub mod concentracion;
pub mod grafo;
pub mod informe;
pub mod numeros;
pub mod orden_afinar;
pub mod orden_canario;
pub mod orden_demanda;
pub mod orden_pulso;
pub mod profundidad;
pub mod registro;
pub mod veredicto;

#[cfg(test)]
mod pruebas;

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::almacen::{Almacen, ModoAlmacen};
use crate::argumentos::Opcion;
use crate::colores::Paleta;
use crate::compat_js::ZonaHoraria;
use crate::config::Config;
use crate::instalador::orden_en_path::orden_de_la_raiz;
use crate::rutas::{directorio_personal, Rutas};

/// Lo que las órdenes toman del mundo exterior; las pruebas lo sustituyen por dobles.
pub struct Entorno<'a> {
    /// Paleta de la salida humana.
    pub paleta: Paleta,
    /// Variables de entorno (`ENGRAM_*`: calibraciones y registro).
    pub config: &'a Config,
    /// Registro del canario por defecto: `Ok(None)` si está desactivado (`off`), `Err` si no se
    /// localiza la raíz de la instalación. Solo se llama sin `--log`.
    pub ruta_registro: &'a dyn Fn() -> Result<Option<PathBuf>, String>,
    /// Base por defecto. Solo se llama sin `--db`.
    pub ruta_base: &'a dyn Fn() -> Result<PathBuf, String>,
    /// Carpeta de datos de la instalación (anclajes del embebedor), si se localiza.
    pub dir_datos: &'a dyn Fn() -> Option<PathBuf>,
    /// Diario de `pulso` (`<raíz>/data/pulse-journal.jsonl`).
    pub ruta_diario: &'a dyn Fn() -> Result<PathBuf, String>,
    /// Directorio personal (de él cuelga `.claude/projects`).
    pub hogar: PathBuf,
    /// Directorio de trabajo actual.
    pub cwd: String,
    /// Reloj (`Date.now()`).
    pub reloj: fn() -> i64,
    /// Zona de las fechas y del «hoy» de `pulso`.
    pub zona: ZonaHoraria,
}

impl Entorno<'_> {
    /// Cómo se teclea `engram <resto>` para la instalación de [`Entorno::dir_datos`].
    pub(crate) fn orden(&self, resto: &str) -> String {
        orden_de_la_raiz((self.dir_datos)().as_deref().and_then(Path::parent), resto)
    }
}

/// `--log <ruta>`: el registro del hook. Lo declaran las cuatro órdenes que lo leen, con un solo texto.
pub(crate) const OPCION_LOG: Opcion = Opcion::valor(
    "log",
    "ruta",
    "JSONL del hook. Por defecto: env ENGRAM_HOOK_LOG.",
);

/// La forma común de una orden: argumentos tras su nombre, entorno y los dos flujos de salida.
pub type Orden = fn(&[String], &Entorno<'_>, &mut dyn Write, &mut dyn Write) -> i32;

/// Punto de entrada del ejecutable: cablea el entorno REAL del proceso, ejecuta `orden` con la
/// salida estándar y devuelve su código de salida.
pub fn ejecutar_proceso(orden: Orden, args: &[String]) -> i32 {
    con_entorno_del_proceso(|e| orden(args, e, &mut std::io::stdout(), &mut std::io::stderr()))
}

/// Cablea el entorno REAL del proceso y ejecuta `f` con él.
fn con_entorno_del_proceso<R>(f: impl FnOnce(&Entorno<'_>) -> R) -> R {
    // `ENGRAM_HOOK_LOG` puede vivir solo en el `.env`: los hooks que escriben el registro lo leen de
    // ahí, así que el canario debe leer el mismo registro.
    let config = crate::consola::instalacion::config_de_consola_del_proceso();
    let ruta_registro = || -> Result<Option<PathBuf>, String> {
        let rutas = Rutas::detectar().map_err(|e| e.to_string())?;
        Ok(rutas.log_hook(config.texto("ENGRAM_HOOK_LOG")))
    };
    let ruta_base = || Rutas::base_de_la_instalacion(&config).map_err(|e| e.to_string());
    let dir_datos = || Rutas::detectar().ok().map(|r| r.datos());
    let ruta_diario = || -> Result<PathBuf, String> {
        Rutas::detectar()
            .map(|r| r.datos().join("pulse-journal.jsonl"))
            .map_err(|e| e.to_string())
    };
    let entorno = Entorno {
        paleta: Paleta::del_proceso(&config),
        config: &config,
        ruta_registro: &ruta_registro,
        ruta_base: &ruta_base,
        dir_datos: &dir_datos,
        ruta_diario: &ruta_diario,
        hogar: PathBuf::from(directorio_personal(&config).unwrap_or_default()),
        cwd: std::env::current_dir()
            .map(|d| d.display().to_string())
            .unwrap_or_default(),
        reloj: crate::compat_js::ahora_ms,
        zona: ZonaHoraria::Sistema,
    };
    f(&entorno)
}

/// Abre la base de una orden: la de `--db` o la de la instalación. Una base inexistente es el
/// código 3 con el mensaje ya impreso (ninguna orden crea el fichero).
pub(crate) fn abrir_base(
    db: Option<&str>,
    modo: ModoAlmacen,
    entorno: &Entorno<'_>,
    err: &mut dyn Write,
) -> Result<Almacen, i32> {
    let p = &entorno.paleta;
    let ruta = match db
        .map(PathBuf::from)
        .map_or_else(|| (entorno.ruta_base)(), Ok)
    {
        Ok(r) => r,
        Err(m) => {
            let _ = writeln!(
                err,
                "{}✗{} no se pudo resolver la base: {m}",
                p.red, p.reset
            );
            return Err(1);
        }
    };
    if !Path::new(&ruta).is_file() {
        let _ = writeln!(
            err,
            "{}✗{} no existe la base {}",
            p.red,
            p.reset,
            ruta.display()
        );
        return Err(3);
    }
    crate::almacen::consola::abrir_con(&ruta, modo, entorno.reloj, entorno.config)
        .map(|(a, _)| a)
        .map_err(|e| {
            let _ = writeln!(err, "{}✗ almacén falló:{} {e}", p.red, p.reset);
            1
        })
}
