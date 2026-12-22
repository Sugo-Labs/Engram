//! `engram almacen reindexar [--db ruta]`: re-embebe el corpus con el modelo cargado en este
//! proceso (porte de `bin/reindex.js` y de la parte de reindexado de `bin/use-embedder.js`).
//! No toca las memorias (contenido, fechas, `content_hash` ni contadores): sustituye los vectores
//! de trigger y de lesson (este, solo donde el tipo lo lleva) y vuelve a sellar el perfil del embebedor, porque el corpus acaba de pasar
//! al espacio del modelo activo. Node reescribía `updated_at` y `content_hash` de cada memoria (su
//! `updateMemory`) y el orden por `updated_at` de los listados dejaba de reflejar la última edición
//! real; aquí no (D-729).
//!
//! Cáscara fina sobre [`reindexar_corpus`] (que también usa el cambio de embebedor): la escritura
//! de vectores es del almacén (`memorias::reembeber`) y el embebedor llega por el [`Entorno`]. Los
//! lotes son de 50, como en Node: cada lote se embebe ANTES de abrir la transacción (embeber es
//! lento y no debe retener la escritura) y se confirma entero, de modo que un fallo del embebedor
//! deja lo anterior ya actualizado y volver a ejecutar la orden completa lo que quede. Se reindexan
//! las memorias ACTIVAS embebibles (no las supersedidas ni los tipos fuera del espacio de
//! similitud). Las pendientes reciben solo el vector de trigger: su lesson no lleva vector
//! (`modelo::lleva_vector`) y el reindexado retira el que arrastrasen de antes. Node sí reembebe la
//! lesson de las pendientes (`reembedAll`): divergencia DA-14 del catálogo diferencial.
//!
//! Códigos de salida: 0 hecho (también con el corpus vacío), 1 falló el reindexado, 2 error de uso,
//! 3 la base no existe.

use std::io::Write;
use std::path::Path;

use super::{abrir_en, resolver_ruta, Entorno};
use crate::almacen::estadisticas::{estadisticas, listar_memorias, FiltrosListado};
use crate::almacen::memorias::reembeber;
use crate::almacen::meta::sellar_perfil;
use crate::almacen::modelo::lleva_vector;
use crate::almacen::pendientes::estado::{condiciones, texto_a_embeber};
use crate::almacen::Espacio;
use crate::almacen::{IdMemoria, ModoAlmacen};
use crate::argumentos::{Gramatica, Leidos};
use crate::compat_js::{a_fijo_js, rellenar_izq_js};
use crate::error::ErrorAlmacen;
use crate::herramientas::FuenteDeDocumento;

/// Memorias por lote (`BATCH_SIZE` de `reindex.js`).
const LOTE: usize = 50;
/// Anchura de la barra de progreso.
const ANCHO_BARRA: usize = 30;
/// Fichero del modelo que se rotula si no hay `ENGRAM_QWEN_GGUF`.
const MODELO_POR_DEFECTO: &str = "Qwen3-Embedding-0.6B-Q8_0.gguf";

/// Declaración de la suborden: de aquí salen la lectura de argumentos y la ayuda.
pub(crate) static GRAMATICA: Gramatica = Gramatica::nueva(
    "almacen reindexar",
    "Re-embebe todo el corpus con el modelo cargado en este proceso y re-sella el perfil.",
)
.con_detalle("Sustituye los vectores de todas las memorias activas.")
.con_pie(
    "Códigos de salida:
  0  OK (también con el corpus vacío)
  1  Falló el reindexado (lo ya procesado queda actualizado; repite la orden)
  2  Error de argumentos
  3  La base no existe",
);

/// `[████░░░]` de `hecho` sobre `total` (el `renderBar` de Node, con `Math.round`).
fn barra(hecho: usize, total: usize) -> String {
    let razon = if total == 0 {
        0.0
    } else {
        hecho as f64 / total as f64
    };
    let llenas = ((razon * ANCHO_BARRA as f64).round() as usize).min(ANCHO_BARRA);
    format!(
        "[{}{}]",
        "█".repeat(llenas),
        "░".repeat(ANCHO_BARRA - llenas)
    )
}

/// Rótulo del modelo activo: `qwen-gguf · <fichero>` (el fichero de `ENGRAM_QWEN_GGUF` tal cual o el
/// de siempre). Node rotulaba el backend por `ENGRAM_EMBEDDING_BACKEND` y, sin él, con un modelo de
/// e5 que ya no existe; aquí el embebedor es uno solo.
fn etiqueta_modelo(config: &crate::config::Config) -> String {
    let modelo = config
        .texto("ENGRAM_QWEN_GGUF")
        .filter(|m| !m.is_empty())
        .unwrap_or(MODELO_POR_DEFECTO);
    format!("qwen-gguf · {modelo}")
}

/// Una memoria a reembeber: su id, el texto de su trigger (con su condición, si es un pendiente que
/// la tiene: ver [`texto_a_embeber`]) y el de su lesson, que es `None` si el
/// tipo no lleva vector de lesson (las pendientes): ni se embebe ni se gasta inferencia en ella.
pub(crate) type AReindexar = (IdMemoria, String, Option<String>);

/// Lo que se reembebe: las memorias activas que llevan vector de trigger, en el orden de
/// `listMemories`. Qué espacios lleva cada tipo lo decide `modelo::lleva_vector`.
pub(crate) fn memorias_a_reindexar(
    almacen: &mut crate::almacen::Almacen,
) -> Result<Vec<AReindexar>, ErrorAlmacen> {
    let (filas, condiciones) = almacen.leer(|l| {
        let filas = listar_memorias(
            l,
            &FiltrosListado {
                limite: Some(1_000_000.0),
                ..FiltrosListado::default()
            },
        )?;
        Ok((filas, condiciones(l)?))
    })?;
    Ok(filas
        .into_iter()
        .filter(|f| lleva_vector(f.tipo.as_deref(), Espacio::Trigger))
        .filter_map(|f| {
            let con_lesson = lleva_vector(f.tipo.as_deref(), Espacio::Lesson);
            let id = IdMemoria::nuevo(f.id).ok()?;
            let condicion = condiciones.get(&id).map(String::as_str);
            let texto = texto_a_embeber(&f.trigger, condicion).into_owned();
            Some((id, texto, con_lesson.then_some(f.lesson)))
        })
        .collect())
}

/// Un fallo del reindexado: a stderr, con el aviso de que se puede repetir. Código 1.
fn fallo(e: &str, entorno: &Entorno<'_>, err: &mut dyn Write) -> i32 {
    let p = &entorno.paleta;
    let _ = write!(
        err,
        "{r}\n\nERROR durante el reembedding:{x}\n  {e}\n\nLas memorias ya procesadas en batches anteriores SÍ están actualizadas.\nVuelve a ejecutar el comando para completar las restantes.\n\n",
        r = p.red,
        x = p.reset
    );
    1
}

/// Ejecuta la suborden.
pub(super) fn ejecutar(
    l: &Leidos,
    entorno: &Entorno<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let ruta = match resolver_ruta(l.valor("db").map(Path::new), entorno, err) {
        Ok(r) => r,
        Err(_) => return 3,
    };
    let regla = "═".repeat(67);
    let _ = write!(
        out,
        "{regla}\n  SUGO Engram — Reembedding completo del corpus\n{regla}\n\n"
    );
    let (mut almacen, _) = match abrir_en(&ruta, ModoAlmacen::Mantenimiento, entorno) {
        Ok(x) => x,
        Err(e) => return fallo(&e.to_string(), entorno, err),
    };
    let total = match almacen.leer(|l| estadisticas(l, false)) {
        Ok(s) => s.total,
        Err(e) => return fallo(&e.to_string(), entorno, err),
    };
    let _ = write!(
        out,
        "Memorias en corpus:  {total}
Backend / modelo:    {}
Tamaño de batch:     {LOTE}

",
        etiqueta_modelo(entorno.config)
    );
    if total == 0 {
        let _ = write!(out, "Corpus vacío. Nada que reembeber.\n\n");
        return 0;
    }
    let _ = write!(out, "Empezando…\n\n");
    let inicio = (entorno.reloj)();
    let hechas = match reindexar_corpus(&mut almacen, entorno.documentos, &mut |hechas, total| {
        let pct = hechas as f64 / total as f64 * 100.0;
        let _ = write!(
            out,
            "\r  {} {}%  ({hechas}/{total})",
            barra(hechas, total),
            rellenar_izq_js(&a_fijo_js(pct, 1), 5),
        );
        let _ = out.flush();
    }) {
        Ok(h) => h,
        Err(e) => return fallo(&e, entorno, err),
    };
    let segundos = ((entorno.reloj)() - inicio) as f64 / 1000.0;
    let _ = write!(
        out,
        "\n\n{regla}\n  OK  {hechas} memorias reembebidas en {}s\n      perfil re-sellado: backend=qwen-gguf\n{regla}\n",
        a_fijo_js(segundos, 1)
    );
    0
}

/// Re-embebe las memorias activas embebibles en lotes de [`LOTE`] y re-sella el perfil del
/// embebedor: el núcleo común de `engram almacen reindexar` y del cambio de embebedor, que solo
/// difieren en cómo cuentan el progreso (`progreso(hechas, total)` tras cada lote confirmado).
/// Devuelve cuántas memorias se reembebieron.
///
/// El perfil se re-sella al ACTIVO: el corpus acaba de pasar a este espacio, así que el sello debe
/// seguirlo (si no, la apertura avisaría de un desajuste inexistente). Con un fallo a mitad NO se
/// re-sella: lo ya procesado queda actualizado y repetir la orden completa lo que falte.
///
/// # Errors
/// El texto del fallo de la lectura, del embebedor o de la escritura.
pub(crate) fn reindexar_corpus(
    almacen: &mut crate::almacen::Almacen,
    documentos: &dyn FuenteDeDocumento,
    progreso: &mut dyn FnMut(usize, usize),
) -> Result<usize, String> {
    let todas = memorias_a_reindexar(almacen).map_err(|e| e.to_string())?;
    let mut hechas = 0usize;
    for lote in todas.chunks(LOTE) {
        reembeber_lote(almacen, documentos, lote)?;
        hechas += lote.len();
        progreso(hechas, todas.len());
    }
    // Causa raíz: sellar `PERFIL_POR_DEFECTO` ignoraba el GGUF configurado, y la apertura (que
    // compara con el perfil de la configuración) avisaba, o con `STRICT` se negaba a abrir, justo
    // tras reindexar. El sello sale del perfil con el que se abrió y se re-embebió.
    let perfil = almacen.perfil().clone();
    almacen
        .escribir(|t| sellar_perfil(t, &perfil))
        .map_err(|e| e.to_string())?;
    Ok(hechas)
}

/// Embebe los triggers y las lessons de `lote` y los escribe en UNA transacción.
fn reembeber_lote(
    almacen: &mut crate::almacen::Almacen,
    documentos: &dyn FuenteDeDocumento,
    lote: &[AReindexar],
) -> Result<(), String> {
    let mut vectores = Vec::with_capacity(lote.len());
    // Primero todos los triggers y luego todas las lessons, como `embedDocumentBatch` x 2.
    let triggers = lote
        .iter()
        .map(|(_, t, _)| documentos.vector_de_documento(t))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    // Solo se embeben las lessons de los tipos que las llevan: es inferencia que no se gasta.
    let lecciones = lote
        .iter()
        .map(|(_, _, l)| {
            l.as_deref()
                .map(|l| documentos.vector_de_documento(l))
                .transpose()
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    for (t, l) in triggers.into_iter().zip(lecciones) {
        vectores.push((t, l));
    }
    almacen
        .escribir(|t| {
            for ((id, _, _), (vt, vl)) in lote.iter().zip(&vectores) {
                reembeber(t, *id, vt, vl.as_deref())?;
            }
            Ok(())
        })
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::config::Config;

    #[test]
    fn la_etiqueta_toma_el_fichero_de_la_variable_o_el_de_siempre() {
        let c = |p: &[(&str, &str)]| Config::desde_pares(p.iter().copied());
        assert_eq!(
            etiqueta_modelo(&c(&[])),
            "qwen-gguf · Qwen3-Embedding-0.6B-Q8_0.gguf"
        );
        assert_eq!(
            etiqueta_modelo(&c(&[("ENGRAM_QWEN_GGUF", "otro.gguf")])),
            "qwen-gguf · otro.gguf"
        );
        // Vacía cuenta como ausente (el `||` de Node).
        assert_eq!(
            etiqueta_modelo(&c(&[("ENGRAM_QWEN_GGUF", "")])),
            "qwen-gguf · Qwen3-Embedding-0.6B-Q8_0.gguf"
        );
    }
}
