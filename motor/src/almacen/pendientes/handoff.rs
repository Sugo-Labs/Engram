//! Capa efímera: handoff de sesión (`type = 'handoff'`, `SparkStore.js:827-1025`).
//!
//! Memoria de TRABAJO: el estado de la tarea en curso que sobrevive a un cierre de sesión o a
//! `/compact` y muere al retomarla. SLOT ÚNICO por `project_scope`, el último que escribe gana: es
//! UN estado, no un histórico. SIN vector (carril PUSH del arranque): no entra en el KNN.
//!
//! El slot se localiza por clave de casado (`clave_de_ambito`), no por cadena literal (fix
//! 2026-07-27 de Node): un handoff guardado con «SUGO-IA» y pedido con «sugo-ia» parecía no
//! existir y el agente concluía que la sesión anterior cerró sin dejar estado. Casar en SQL
//! exigiría una función de usuario o una columna de clave que duplicarían el normalizador; como
//! hay un puñado de filas (una por proyecto con trabajo a medias), se leen todas y se filtran en
//! memoria, y la clave de casado sigue teniendo una sola fuente.
//!
//! Puerta pública: [`guardar_handoff`], [`leer_handoff`], [`leer_handoff_vivo`], [`listar_handoffs`],
//! [`listar_handoffs_vivos`], [`esta_vivo`], [`limpiar_handoff`], [`barrer_handoffs`] y
//! [`ResultadoLimpieza`].

use super::ResultadoCreacion;
use crate::almacen::id::IdMemoria;
use crate::almacen::memorias::{borrar, hash_de_contenido};
use crate::almacen::modelo::{columnas_memoria, tipo_relevo, CampoFila, Memoria};
use crate::almacen::poda::corte_de_poda;
use crate::almacen::sqlite::NumeroJs;
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::compat_js::{iso_desde_ms, longitud_utf16, recortar_js};
use crate::error::ErrorAlmacen;
use crate::vocabulario::clave_de_ambito;

/// Tope del resumen (mapeado a `trigger`), como un Spark (`SparkStore.HANDOFF_RESUMEN_MAX`).
const RESUMEN_MAX: usize = 150;
/// Tope del detalle (mapeado a `lesson`): más holgado que un Spark, es volcado de trabajo. Se
/// valida aquí y no con un `CHECK` de SQL (mesa de 2026-07-12).
pub const DETALLE_MAX: usize = 1500;

/// Desempate `id ASC`: ver `memorias.rs`.
/// SparkStore.listHandoffs, solo los slots vivos (`SparkStore.js:888`).
const LISTAR_ACTIVOS: &str = concat!(
    "SELECT ",
    columnas_memoria!(),
    " FROM memories WHERE type = '",
    tipo_relevo!(),
    "' AND superseded_by IS NULL ORDER BY updated_at DESC, id ASC"
);
/// SparkStore.listHandoffs, todos (`activeOnly: false`).
const LISTAR_TODOS: &str = concat!(
    "SELECT ",
    columnas_memoria!(),
    " FROM memories WHERE type = '",
    tipo_relevo!(),
    "' ORDER BY updated_at DESC, id ASC"
);
/// SparkStore.upsertHandoff, pisar el slot en su sitio (`SparkStore.js:959`).
const PISAR: &str = "UPDATE memories SET trigger = ?1, lesson = ?2, evidence = ?3, content_hash = ?4, updated_at = ?5 WHERE id = ?6";
/// SparkStore.upsertHandoff, slot nuevo (`SparkStore.js:968`).
const INSERTAR: &str = concat!("INSERT INTO memories (trigger, lesson, type, evidence, content_hash, project_scope, created_at, updated_at, recall_count) VALUES (?1, ?2, '", tipo_relevo!(), "', ?3, ?4, ?5, ?6, ?7, 0)");
/// SparkStore.sweepStaleHandoffs (`SparkStore.js:1022`), en dos tiempos: ver [`barrer_handoffs`].
const CADUCADOS: &str = concat!(
    "SELECT id FROM memories WHERE type = '",
    tipo_relevo!(),
    "' AND updated_at < ?1"
);

/// Lo que devolvía `clearHandoff`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResultadoLimpieza {
    /// `true` si había algún slot que limpiar.
    pub limpiado: bool,
    /// Id del slot vigente (el más reciente) si había alguno.
    pub id: Option<IdMemoria>,
}

/// Todas las filas de handoff, recientes primero (`listHandoffs`). NO aplica el plazo: es una
/// lectura cruda del almacén; el plazo lo decide la capa de dominio.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn listar_handoffs(l: &Lectura<'_>, solo_activos: bool) -> Result<Vec<Memoria>, ErrorAlmacen> {
    let sql = if solo_activos {
        LISTAR_ACTIVOS
    } else {
        LISTAR_TODOS
    };
    Ok(l.conexion().preparar(sql)?.filas(&[], Memoria::de_fila)?)
}

/// ¿Sigue vivo un handoff actualizado en `actualizado`? Más viejo que el plazo cuenta como
/// inexistente aunque el barrido del cierre no haya corrido. Único dueño del criterio: lo comparten
/// la herramienta `handoff get` y el arranque.
pub fn esta_vivo(actualizado: i64, ahora: i64, ttl_ms: f64) -> bool {
    ahora.saturating_sub(actualizado) as f64 <= ttl_ms
}

/// Los handoffs activos que [`esta_vivo`] da por vigentes, recientes primero.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn listar_handoffs_vivos(
    l: &Lectura<'_>,
    ahora: i64,
    ttl_ms: f64,
) -> Result<Vec<Memoria>, ErrorAlmacen> {
    Ok(listar_handoffs(l, true)?
        .into_iter()
        .filter(|h| esta_vivo(h.updated_at, ahora, ttl_ms))
        .collect())
}

/// Filas de handoff que casan con `ambito` por clave de casado (`#findHandoffRows`). `None`
/// («sin proyecto») casa solo con `None`, nunca con el slot de un proyecto concreto.
fn filas_del_slot(
    l: &Lectura<'_>,
    ambito: Option<&str>,
    solo_activos: bool,
) -> Result<Vec<Memoria>, ErrorAlmacen> {
    let clave = clave_de_ambito(ambito);
    Ok(listar_handoffs(l, solo_activos)?
        .into_iter()
        .filter(|f| clave_de_ambito(f.project_scope.as_deref()) == clave)
        .collect())
}

/// `content_hash` de un handoff: único dueño de su fórmula, que usan tanto su escritura como
/// `migrar_hashes_legacy`. Invariante: el hash sale solo de columnas guardadas (ámbito almacenado,
/// `trigger` = resumen, `lesson` = detalle) y lleva el ámbito para que dos proyectos con el mismo
/// texto no colisionen; si la migración lo recalculara con `(trigger, lesson)` a secas lo
/// reescribiría en cada `repair`.
pub(crate) fn hash_de_handoff(ambito: Option<&str>, resumen: &str, detalle: &str) -> String {
    hash_de_contenido(
        &format!("handoff:{}:{resumen}", ambito.unwrap_or("")),
        detalle,
    )
}

/// Crea o PISA el handoff de un proyecto (`upsertHandoff`). Si hay un slot activo del mismo
/// proyecto (por clave de casado) se pisa en su sitio, conservando id y el `project_scope`
/// almacenado («normalizar para casar, display para mostrar»); no se encadena supersede, lo pisado
/// nunca vivió como conocimiento.
///
/// Si el corpus arrastra equivalentes en otra caja de antes del fix, el más reciente se pisa y los
/// demás se BORRAN ANTES del `UPDATE`: `content_hash` es UNIQUE y el hash nuevo podría chocar con
/// el de un equivalente que siguiera en la tabla. El hash incluye el ámbito para que dos
/// proyectos con el mismo texto no colisionen.
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si el resumen o el detalle no son válidos; también si falla la lectura
/// o la escritura en SQLite.
pub fn guardar_handoff(
    t: &mut Transaccion<'_>,
    resumen: &str,
    detalle: Option<&str>,
    ambito: Option<&str>,
) -> Result<ResultadoCreacion, ErrorAlmacen> {
    if recortar_js(resumen).is_empty() {
        return Err(ErrorAlmacen::regla(
            "upsertHandoff: resumen es obligatorio (string no vacío)",
        ));
    }
    let largo = longitud_utf16(resumen);
    if largo > RESUMEN_MAX {
        return Err(ErrorAlmacen::regla(format!(
            "upsertHandoff: resumen de {largo} chars supera el máximo de {RESUMEN_MAX}"
        )));
    }
    // Sin detalle propio se reutiliza el resumen: `lesson` es NOT NULL y no vacía.
    let detalle = match detalle {
        Some(d) if !recortar_js(d).is_empty() => d,
        _ => resumen,
    };
    let largo = longitud_utf16(detalle);
    if largo > DETALLE_MAX {
        return Err(ErrorAlmacen::regla(format!(
            "upsertHandoff: detalle de {largo} chars supera el máximo de {DETALLE_MAX}"
        )));
    }

    t.anidada(|t| {
        let filas = filas_del_slot(&t.lectura(), ambito, true)?;
        let ahora = t.lectura().ahora();
        let evidencia = format!("Handoff guardado {}", iso_desde_ms(ahora));
        if let Some((destino, sobrantes)) = filas.split_first() {
            for dup in sobrantes {
                borrar(t, dup.id)?;
            }
            // El hash usa el ámbito ALMACENADO de la fila, no el recibido: la columna no se toca y
            // el hash debe seguir coherente con lo que hay en ella.
            let hash = hash_de_handoff(destino.project_scope.as_deref(), resumen, detalle);
            t.conexion().preparar(PISAR)?.ejecutar(&[
                &resumen,
                &detalle,
                &evidencia,
                &hash,
                &NumeroJs::from(ahora),
                &NumeroJs::from(destino.id),
            ])?;
            return Ok(ResultadoCreacion {
                id: destino.id,
                creada: false,
            });
        }
        let hash = hash_de_handoff(ambito, resumen, detalle);
        let c = t.conexion();
        c.preparar(INSERTAR)?.ejecutar(&[
            &resumen,
            &detalle,
            &evidencia,
            &hash,
            &ambito,
            &NumeroJs::from(ahora),
            &NumeroJs::from(ahora),
        ])?;
        Ok(ResultadoCreacion {
            id: IdMemoria::ultimo_insertado(c)?,
            creada: true,
        })
    })
}

/// Handoff activo de un proyecto (`getHandoff`); con equivalentes en otra caja gana el más
/// reciente, el mismo que pisa [`guardar_handoff`]. Sin plazo (lo aplica la capa de dominio).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn leer_handoff(
    l: &Lectura<'_>,
    ambito: Option<&str>,
) -> Result<Option<Memoria>, ErrorAlmacen> {
    Ok(filas_del_slot(l, ambito, true)?.into_iter().next())
}

/// [`leer_handoff`] si [`esta_vivo`]: uno pasado de plazo cuenta como inexistente.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn leer_handoff_vivo(
    l: &Lectura<'_>,
    ambito: Option<&str>,
    ahora: i64,
    ttl_ms: f64,
) -> Result<Option<Memoria>, ErrorAlmacen> {
    Ok(leer_handoff(l, ambito)?.filter(|h| esta_vivo(h.updated_at, ahora, ttl_ms)))
}

/// Borra FÍSICAMENTE el handoff de un proyecto (`clearHandoff`), al retomar el trabajo. Borra TODAS
/// las filas que casan por clave de casado (dos cajas del mismo proyecto son el mismo slot; dejar
/// una sería un fantasma que el siguiente arranque inyectaría como trabajo a medias) y devuelve el
/// id del vigente. Idempotente.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura o el borrado en SQLite.
pub fn limpiar_handoff(
    t: &mut Transaccion<'_>,
    ambito: Option<&str>,
) -> Result<ResultadoLimpieza, ErrorAlmacen> {
    t.anidada(|t| {
        let filas = filas_del_slot(&t.lectura(), ambito, false)?;
        let Some(primera) = filas.first() else {
            return Ok(ResultadoLimpieza {
                limpiado: false,
                id: None,
            });
        };
        for f in &filas {
            borrar(t, f.id)?;
        }
        Ok(ResultadoLimpieza {
            limpiado: true,
            id: Some(primera.id),
        })
    })
}

/// Barrido del plazo blando: borra los handoffs con `updated_at` anterior a `ahora - ttl_ms` y
/// devuelve cuántos (`sweepStaleHandoffs`).
///
/// Node hacía un `DELETE` directo porque «un handoff nunca tiene vector»; aquí se leen los ids y se
/// borran por [`borrar`], el único camino de borrado, para que la copia de vectores en memoria no
/// pueda desincronizarse si una herramienta externa dejó alguno. Son un puñado de filas.
///
/// # Errors
///
/// [`ErrorAlmacen::Regla`] si `ttl_ms` es negativo (ver `corte_de_poda`); los de SQLite.
pub fn barrer_handoffs(
    t: &mut Transaccion<'_>,
    ttl_ms: i64,
    ahora: i64,
) -> Result<u64, ErrorAlmacen> {
    // Un TTL negativo ponía el corte en el futuro y barría TODOS los handoffs (auditoría 09/12,
    // M4-06): se rechaza antes de abrir nada.
    let corte = corte_de_poda(ahora, ttl_ms as f64)?;
    t.anidada(|t| {
        let ids = t
            .conexion()
            .preparar(CADUCADOS)?
            .filas(&[&NumeroJs(corte)], |f| IdMemoria::leer(f, 0))?;
        let mut borrados = 0;
        for id in ids {
            if borrar(t, id)? {
                borrados += 1;
            }
        }
        Ok(borrados)
    })
}
