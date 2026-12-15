//! `engram doctor`: diagnóstico del entorno de ejecución (porte de `bin/doctor.js`, de las
//! detecciones de `src/device.js` y `src/accelerator.js` y de la parte de corpus de
//! `SparkStore.checkLessonVectorStatus`). No modifica nada: es seguro en cualquier máquina.
//!
//! Troceado por responsabilidad:
//! - [`diagnostico`]: reúne los datos y decide (dispositivo, gráfica, cobertura); forma JSON.
//! - `texto`: el informe humano.
//! - este módulo: argumentos, apertura de la base en solo lectura, flujo y entrada del proceso.
//!
//! Qué cambia respecto a Node (la lista completa de campos, en D-165): lo que
//! era de Node o de `npm` (versión de Node, `node-llama-cpp`, `nvidia-smi`, `nvcc`, la sonda de
//! Vulkan) se sustituye por lo equivalente del ejecutable: su versión, su inferencia propia y el
//! sondeo del controlador CUDA de `inferencia::gpu`, que es el mismo que usa el reranker.
//!
//! Códigos de salida: 0 hecho (también si la base no se pudo leer: eso es parte del diagnóstico y
//! sale en `corpus_status`), 2 error de uso, 3 se pidió con `--db` una base que no existe.

pub mod diagnostico;
#[cfg(test)]
mod pruebas;
mod texto;

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::actualizador::Version;
use crate::almacen::consola::{abrir_en, con_entorno_de_proceso, Entorno};
use crate::almacen::memorias::{cobertura_leccion, Cobertura};
use crate::almacen::{ModoAlmacen, OrigenCarga};
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::config::Config;
use crate::consola::instalacion::Instalacion;
use crate::inferencia::dispositivo::Plataforma;
use crate::json::escribir_sangrado;
use crate::rutas::Rutas;
use diagnostico::{diagnosticar, Maquina};

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva(
    "doctor",
    "diagnóstico del entorno (modelo, GPU, dispositivo, corpus)",
)
.con_detalle(
    "Inspecciona la versión del ejecutable, el embebedor activo y su modelo, la GPU NVIDIA y el
dispositivo que se usaría, y el estado del corpus. NO modifica nada.",
)
.con_opciones(&[Opcion::JSON, Opcion::DB]);

/// Argumentos ya analizados.
struct Argumentos {
    json: bool,
    db: Option<PathBuf>,
}

fn argumentos(l: &Leidos) -> Argumentos {
    Argumentos {
        json: l.hay("json"),
        db: l.valor("db").map(PathBuf::from),
    }
}

/// Lee la cobertura del corpus en solo lectura; cualquier fallo es el texto del informe.
fn leer_corpus(ruta: &Path, entorno: &Entorno<'_>) -> Result<Cobertura, String> {
    if !ruta.is_file() {
        return Err(format!("no existe la base {}", ruta.display()));
    }
    let (mut almacen, _) =
        abrir_en(ruta, ModoAlmacen::SoloLectura, entorno).map_err(|e| e.mensaje_cliente())?;
    // Una base de Node sin migrar (esquema 0 o 1) se abre en solo lectura desde sus `vec0`, pero
    // aún no tiene las tablas de vectores que cuenta la cobertura: sin esta salida el informe
    // daba el error crudo de SQLite («no such table: memory_vectors_lesson»).
    if almacen.origen() == OrigenCarga::Vec0 {
        return Err("base sin migrar: ejecuta `engram almacen migrar`".to_owned());
    }
    almacen
        .leer(cobertura_leccion)
        .map_err(|e| e.mensaje_cliente())
}

/// Ejecuta la orden. `maquina` se pide DESPUÉS de analizar los argumentos: así `--ayuda` y un
/// error de uso no tocan el controlador de la gráfica.
pub fn ejecutar(
    args: &[String],
    entorno: &Entorno<'_>,
    maquina: &dyn Fn() -> Maquina,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    ejecutar_con_config(args, entorno, entorno.config, maquina, out, err)
}

/// [`ejecutar`] diagnosticando con `config` en vez de la del entorno: es la que lleva el `.env` de la
/// instalación ya cargado (ver [`ejecutar_con_instalacion`]).
fn ejecutar_con_config(
    args: &[String],
    entorno: &Entorno<'_>,
    config: &Config,
    maquina: &dyn Fn() -> Maquina,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let p = &entorno.paleta;
    let a = match GRAMATICA.leer(args, out, err) {
        Ok(l) => argumentos(&l),
        Err(codigo) => return codigo,
    };
    // Una `--db` explícita que no existe es un error de quien llama; la base por defecto ausente
    // es un hecho del entorno y va en el informe (el doctor es justo para eso).
    if let Some(db) = &a.db {
        if !db.is_file() {
            let _ = writeln!(
                err,
                "{}✗{} no existe la base {}",
                p.red,
                p.reset,
                db.display()
            );
            return 3;
        }
    }
    let corpus = match a
        .db
        .clone()
        .map_or_else(|| (entorno.ruta_por_defecto)(), Ok)
    {
        Ok(ruta) => leer_corpus(&ruta, entorno),
        Err(m) => Err(m),
    };
    let d = diagnosticar(config, &maquina(), corpus);
    if a.json {
        let _ = writeln!(
            out,
            "{}",
            escribir_sangrado(&d.a_json()).unwrap_or_else(|_| "{}".to_owned())
        );
    } else {
        let _ = write!(out, "{}", texto::informe(&d, p));
    }
    0
}

/// La máquina real: versión y plataforma del ejecutable, rutas de la instalación y el sondeo del
/// controlador de la gráfica. Sin raíz localizable se usa la carpeta actual (el informe dirá que
/// el modelo no está).
fn maquina_del_proceso() -> Maquina {
    let rutas = Rutas::detectar().unwrap_or_else(|_| Rutas::desde_raiz("."));
    Maquina {
        version: Version::texto_del_ejecutable().to_owned(),
        plataforma: format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
        sistema: Plataforma::actual(),
        rutas,
        sondeo: crate::inferencia::gpu::sondear(),
    }
}

/// El diagnóstico de ESTA máquina con la cobertura del corpus ya leída por quien llama (el demonio
/// la lee de su propio almacén abierto, sin abrir una segunda conexión). Dueño único de cómo se
/// toma la máquina real: la orden `engram doctor` y `GET /api/doctor` del REST local diagnostican
/// con lo mismo. Sondea el controlador de la gráfica, así que puede tardar: quien lo sirva a una
/// interfaz debe acotarlo y cachearlo.
pub fn diagnostico_del_proceso(
    config: &Config,
    corpus: Result<Cobertura, String>,
) -> diagnostico::Diagnostico {
    diagnosticar(config, &maquina_del_proceso(), corpus)
}

/// [`ejecutar`] con el `.env` de la instalación cargado sobre la configuración del entorno.
///
/// Causa raíz que evita: la consola construye su configuración solo con el entorno del proceso,
/// pero el demonio lee además el `.env`; un ajuste que vive solo en el `.env` (p. ej. el dispositivo
/// del reranker) hacía que el diagnóstico describiera un motor distinto del que corre. Precedencia
/// igual que en el demonio: lo definido en el entorno del proceso manda sobre el `.env`. Un `.env`
/// ausente no cambia nada; uno ilegible se avisa y se sigue con el entorno que hay.
fn ejecutar_con_instalacion(
    args: &[String],
    entorno: &Entorno<'_>,
    maquina: &dyn Fn() -> Maquina,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let config = match Instalacion::del_entorno(entorno) {
        Some(instalacion) => instalacion
            .config_con_env(entorno.config)
            .unwrap_or_else(|e| {
                let _ = writeln!(err, "[doctor] aviso: {e}");
                entorno.config.clone()
            }),
        None => entorno.config.clone(),
    };
    ejecutar_con_config(args, entorno, &config, maquina, out, err)
}

/// Punto de entrada del ejecutable: el entorno real y los flujos del proceso.
pub fn ejecutar_proceso(args: &[String]) -> i32 {
    con_entorno_de_proceso(|entorno, out, err| {
        ejecutar_con_instalacion(args, entorno, &maquina_del_proceso, out, err)
    })
}
