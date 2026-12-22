//! `admin.status`: la foto del demonio para la consola, la extensión y el servicio de arranque.
//!
//! Forma idéntica a la de Node (mismas claves y mismo orden). Lo que el demonio no tiene lo dice
//! tal como es, sin fingir: el bloque `hive` es el del puente con la Colmena (ver [`crate::demonio::colmena`]) y el panel REST dice su puerto solo si está en marcha.
//! `embedder.loaded` es el estado REAL del modelo (precalentado o cargado por la primera petición,
//! como el `embedderLoaded()` de Node); sin modelos enchufados, `false`.
//!
//! Decisiones de este porte (D-52, pendientes de revisión del dueño):
//!
//! - `embedder.runtime`: Node daba `node-llama-cpp <versión>`; aquí el motor de inferencia es el
//!   propio y se dice `engram-motor`. Un texto y no `null` para que un consumidor que lo trate como
//!   cadena no falle.
//! - `embedder.device` es `cpu` y `device_status` el de «sin decidir»: sin GPU (decisión de la
//!   migración) no hay nada más que contar.
//! - `embedder.device_status.reranker`: el dispositivo del reranker (clave añadida; Node no la
//!   tiene porque su `device_status` era uno para los dos modelos). Ver `ficha_dispositivo_reranker`.
//! - `source_version`: en Node, la versión del `package.json` de la raíz leída en caliente (deriva
//!   del proceso vivo frente al repositorio). La versión del producto es la del ejecutable
//!   (D-723), así que es la de este proceso; el campo se conserva porque la extensión lo lee.
//! - `turn_log`: cuántas medidas de turnos hay por hacer y cuántas se registraron, se descartaron o
//!   fallaron desde el arranque (clave añadida al final; Node medía dentro del turno y no tenía cola).
//!
//! Puerta pública: [`status`], [`CAMPO_MEDIDAS`], [`CAMPO_DESCARTADAS`],
//! [`CAMPO_FALLIDAS`].

use crate::actualizador::version::Version;
use crate::compat_js::ahora_ms;
use crate::demonio::estado::Estado;
use crate::demonio::reparto::{Peticion, Resultado};
use crate::demonio::PROTO;
use crate::json::{objeto, Valor};
use crate::regex::Regex;
use crate::rutas::Rutas;
use crate::tuberia::compat_node::ContextoRutas;
use std::sync::OnceLock;

/// Dimensión de los vectores del embebedor por defecto (Qwen3-Embedding-0.6B).
const DIMENSION_QWEN: f64 = 1024.0;

/// Bloque de la foto con el recuento de las medidas de los turnos.
pub const CAMPO_MEDIDAS: &str = "turn_log";
/// Medidas descartadas, dentro de [`CAMPO_MEDIDAS`]: lo que lee `engram verificar`.
pub const CAMPO_DESCARTADAS: &str = "dropped";
/// Medidas fallidas, dentro de [`CAMPO_MEDIDAS`]: lo que lee `engram verificar`.
pub const CAMPO_FALLIDAS: &str = "failed";

fn texto(t: &str) -> Valor {
    Valor::Texto(t.to_string())
}

fn texto_o_nulo(t: Option<String>) -> Valor {
    t.map_or(Valor::Nulo, Valor::Texto)
}

/// Token de cuantización del nombre del fichero (`...-Q8_0.gguf` da `Q8_0`) en vez de dejarlo
/// escrito a mano: si un día se sirve otra cuantización, el estado no miente.
fn cuantizacion(base: &str) -> Option<String> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    let r = Regex::constante(&R, "(Q\\d+(?:_[A-Z0-9]+)*|BF16|F16|F32)", "i")?;
    let c = r.buscar(base).ok()??;
    c.grupo(1).map(str::to_uppercase)
}

/// Dispositivo del reranker (la GPU solo acelera ese modelo; el embebedor corre siempre en el
/// procesador): GPU o procesador, el motivo si se pidió GPU y no se usa (`failure`) y las caídas a
/// mitad de un recall (`fallbacks`, G-7). Vive dentro de `device_status` y no como clave nueva de
/// la foto para conservar la forma de Node (esa clave la normaliza el diferencial como «dependiente
/// del runtime»). Es `null` con el reranker fuera de memoria: mirar no lo carga (son ~650 MB), y
/// quien quiera saber qué DECIDIRÍA sin cargarlo tiene `engram doctor`.
fn ficha_dispositivo_reranker(e: &Estado) -> Valor {
    let Some(est) = e
        .opciones
        .modelos
        .as_ref()
        .and_then(|m| m.estado_reranker())
    else {
        return Valor::Nulo;
    };
    let mut ficha = est.a_json();
    if let Valor::Objeto(o) = &mut ficha {
        o.insertar("fallbacks", Valor::Numero(est.caidas as f64));
        o.insertar(
            "last_fallback",
            est.ultima_caida.as_deref().map_or(Valor::Nulo, texto),
        );
    }
    ficha
}

/// Ficha del embebedor: metadatos reales de entorno y disco, SIN cargar nada.
fn ficha_embebedor(e: &Estado) -> Valor {
    let o = &e.opciones;
    let backend = o
        .config
        .texto("ENGRAM_EMBEDDING_BACKEND")
        .filter(|b| !b.is_empty())
        .unwrap_or(crate::recall::anclajes::BACKEND_POR_DEFECTO);
    let estado_dispositivo = objeto([
        ("requested", texto("cpu")),
        ("source", texto("default")),
        ("active", texto("cpu")),
        ("device_name", Valor::Nulo),
        ("fallback", Valor::Nulo),
        ("warnings", Valor::Lista(Vec::new())),
        ("hardware", Valor::Nulo),
        ("runtime_loaded", Valor::Booleano(false)),
        ("reranker", ficha_dispositivo_reranker(e)),
    ]);
    if backend != crate::recall::anclajes::BACKEND_POR_DEFECTO {
        return objeto([
            ("loaded", Valor::Booleano(false)),
            ("backend", texto(backend)),
            ("model", Valor::Nulo),
            ("quant", Valor::Nulo),
            ("dim", Valor::Nulo),
            ("gguf", Valor::Nulo),
            ("gguf_bytes", Valor::Nulo),
            ("runtime", Valor::Nulo),
            ("device", texto("cpu")),
            ("device_status", estado_dispositivo),
        ]);
    }
    let gguf = Rutas::desde_raiz(&o.raiz)
        .modelo_embebedor(o.config.texto("ENGRAM_QWEN_GGUF"))
        .to_string_lossy()
        .into_owned();
    let cargado = o.modelos.as_ref().is_some_and(|m| m.embebedor_cargado());
    let base = ContextoRutas::del_proceso().nombre_base(&gguf);
    let bytes = std::fs::metadata(&gguf)
        .ok()
        .map_or(Valor::Nulo, |m| Valor::Numero(m.len() as f64));
    objeto([
        ("loaded", Valor::Booleano(cargado)),
        ("backend", texto(backend)),
        ("model", texto("Qwen3-Embedding-0.6B")),
        ("quant", texto_o_nulo(cuantizacion(&base))),
        ("dim", Valor::Numero(DIMENSION_QWEN)),
        ("gguf", Valor::Texto(gguf)),
        ("gguf_bytes", bytes),
        ("runtime", texto("engram-motor")),
        ("device", texto("cpu")),
        ("device_status", estado_dispositivo),
    ])
}

/// El bloque `http`: `{enabled: false}` o `{enabled: true, port}` (lo que la extensión sondea para
/// saber a dónde apuntar el navegador).
fn http(e: &Estado) -> Valor {
    match e.puerto_rest() {
        Some(puerto) => objeto([
            ("enabled", Valor::Booleano(true)),
            ("port", Valor::Numero(f64::from(puerto))),
        ]),
        None => objeto([("enabled", Valor::Booleano(false))]),
    }
}

/// El recuento de las medidas de los turnos ([`crate::demonio::medidas`]).
fn medidas(e: &Estado) -> Valor {
    let c = e.medidas.contadores();
    objeto([
        ("pending", Valor::Numero(c.pendientes as f64)),
        ("recorded", Valor::Numero(c.registradas as f64)),
        (CAMPO_DESCARTADAS, Valor::Numero(c.descartadas as f64)),
        (CAMPO_FALLIDAS, Valor::Numero(c.fallidas as f64)),
    ])
}

/// `admin.status`.
///
/// # Errors
///
/// Nunca falla: devuelve `Result` por la firma común de los manejadores ([`Resultado`]).
pub fn status(p: &Peticion) -> Resultado {
    Ok(foto(p.estado))
}

/// La foto del demonio, sin más entrada que su estado: la sirven `admin.status` por la tubería y
/// `GET /api/daemon/status` del REST local (`{daemon: foto}`), y así las dos superficies enseñan
/// siempre lo mismo.
pub(in crate::demonio) fn foto(e: &Estado) -> Valor {
    let o = &e.opciones;
    let uptime = if e.inicio_ms > 0 {
        ahora_ms() - e.inicio_ms
    } else {
        0
    };
    let ruta_bd = ContextoRutas::del_proceso().resolver(&o.ruta_bd.to_string_lossy());
    // `Math.round(graceMs / 60000)`: la mitad hacia arriba.
    let gracia_min = (o.descarga.gracia.as_secs_f64() / 60.0 + 0.5).floor();
    objeto([
        ("version", texto(&o.version)),
        (
            "source_version",
            Valor::Texto(Version::texto_del_ejecutable().to_string()),
        ),
        ("proto", Valor::Numero(PROTO as f64)),
        ("pid", Valor::Numero(f64::from(std::process::id()))),
        ("uptime_ms", Valor::Numero(uptime as f64)),
        ("db_path", Valor::Texto(ruta_bd)),
        ("sessions", Valor::Numero(e.sesiones.total() as f64)),
        ("embedder", ficha_embebedor(e)),
        ("hive", e.colmena.bloque_hive()),
        ("http", http(e)),
        (
            "unload_idle",
            objeto([
                ("enabled", Valor::Booleano(o.descarga.activa)),
                ("grace_min", Valor::Numero(gracia_min)),
                ("armed", Valor::Booleano(e.descarga_armada())),
            ]),
        ),
        (CAMPO_MEDIDAS, medidas(e)),
    ])
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn cuantizacion_del_nombre_del_fichero() {
        assert_eq!(
            cuantizacion(crate::rutas::MODELO_EMBEBEDOR).as_deref(),
            Some("Q8_0")
        );
        assert_eq!(cuantizacion("m-q4_k_m.gguf").as_deref(), Some("Q4_K_M"));
        assert_eq!(cuantizacion("m-f16.gguf").as_deref(), Some("F16"));
        assert_eq!(cuantizacion("modelo.gguf"), None);
    }
}
