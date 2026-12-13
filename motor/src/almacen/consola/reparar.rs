//! `engram almacen reparar [--dry-run]`: la reparación del corpus entera, en dos fases.
//!
//! 1. Vectores SUELTOS (los de [`Almacen::reparar`]): los que sobran en el índice (sin memoria,
//!    de un tipo no embebible o malformados). Es lo propio del almacén de Rust.
//! 2. Lo que hacía `bin/repair.js`: re-embeber los vectores ausentes, migrar los `content_hash`
//!    legacy, fusionar o reetiquetar las sesiones mal etiquetadas y retejer el grafo.
//!
//! Cáscara fina: la fase 2 es de `herramientas::consulta::reparar_corpus`, el MISMO código que la
//! herramienta MCP `repair` (una sola regla, un solo dueño); aquí solo se abre el almacén, se le
//! pasa el embebedor del entorno y se presenta el resultado. Si el embebedor falla, la fase 1 ya
//! está hecha y los vectores calculados antes del fallo, guardados: repetir la orden completa lo
//! que quede.
//!
//! Por qué se abre en mantenimiento TAMBIÉN con `--dry-run`: los pasos de la fase 2 corren dentro
//! de una transacción de escritura (confirman sin cambiar nada en simulacro) y una conexión de
//! solo lectura no puede ni abrirla. La comprobación previa en solo lectura (esquema migrado)
//! va antes, de modo que una base sin migrar se niega sin que la apertura de mantenimiento llegue
//! a migrar nada.

use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

use super::{abrir_en, emitir, presentar, Argumentos, Entorno};
use crate::almacen::ModoAlmacen;
use crate::error::ErrorAlmacen;
use crate::herramientas::consulta::reparar_corpus;
use presentar::linea_json;

/// Ejecuta la suborden sobre `ruta` (ya resuelta y comprobada). `Err` es un fallo del almacén que
/// la cáscara de `almacen` presenta con su cabecera; el del embebedor se presenta aquí.
pub(super) fn ejecutar(
    a: &Argumentos,
    ruta: &Path,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, ErrorAlmacen> {
    let p = &entorno.paleta;
    // La simulación va SIEMPRE primero y en solo lectura: además de ser lo pedido con `--dry-run`,
    // hace de comprobación previa (sobre un esquema sin migrar se niega).
    let simulada = abrir_en(ruta, ModoAlmacen::SoloLectura, entorno)?
        .0
        .reparar(true)?;
    let (mut almacen, _) = abrir_en(ruta, ModoAlmacen::Mantenimiento, entorno)?;
    let sueltos = if a.simular {
        simulada
    } else {
        almacen.reparar(false)?
    };
    let base = Mutex::new(almacen);
    let mut registro = Vec::new();
    let datos = (entorno.dir_datos)();
    let corpus = reparar_corpus(
        &base,
        entorno.documentos,
        datos.as_deref(),
        (entorno.reloj)(),
        a.simular,
        &mut registro,
    );
    // Los avisos de los pasos que Node tragaba van por stderr, como el registro del proceso.
    for linea in &registro {
        let _ = writeln!(err, "{linea}");
    }
    match corpus {
        Ok(corpus) => {
            emitir(
                a,
                out,
                || linea_json(&presentar::reparacion_json(&sueltos, &corpus)),
                || presentar::reparacion_texto(&sueltos, &corpus, p),
            );
            Ok(0)
        }
        Err(corte) => {
            if !a.json {
                let _ = write!(out, "{}", presentar::reparacion_sueltos_texto(&sueltos, p));
            }
            let _ = writeln!(
                err,
                "{}✗ reparación interrumpida:{} {}",
                p.red,
                p.reset,
                corte.mensaje()
            );
            Ok(1)
        }
    }
}
