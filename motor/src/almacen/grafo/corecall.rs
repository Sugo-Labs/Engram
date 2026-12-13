//! Co-recall Hebbiano: registrarlo (`Graph.recordCoRecall`, `Graph.js:283`) y podar sus marcas
//! provisionales (`Graph.pruneCoRecall`, `Graph.js:335`).
//!
//! Es la señal irrepetible del grafo: cada turno en que dos o más memorias resultan útiles juntas
//! y no se registra se pierde para siempre. La consume el refresco de PMI como co-ocurrencia real.
//!
//! Puerta pública: [`registrar_corecall`] y [`podar_corecall`].

use crate::almacen::id::IdMemoria;
use crate::almacen::poda::corte_de_poda;
use crate::almacen::sqlite::NumeroJs;
use crate::almacen::transaccion::Transaccion;
use crate::error::ErrorAlmacen;

/// `Graph.recordCoRecall`, upsert de un par (`Graph.js:288`). `ON CONFLICT` lo resuelve SQLite.
const REGISTRAR_CORECALL: &str = "INSERT INTO memory_corecall (memory_id_a, memory_id_b, cooccurrence_count, last_seen_at) VALUES (?1, ?2, 1, ?3) ON CONFLICT(memory_id_a, memory_id_b) DO UPDATE SET cooccurrence_count = cooccurrence_count + 1, last_seen_at = excluded.last_seen_at";
/// `Graph.pruneCoRecall` (`Graph.js:338`): los pares vistos UNA vez y fuera de la ventana de gracia.
const PODAR_CORECALL: &str =
    "DELETE FROM memory_corecall WHERE cooccurrence_count = 1 AND last_seen_at < ?1";

/// Registra el co-recall de un conjunto de memorias (`Graph.recordCoRecall`, `Graph.js:283`):
/// una arista Hebbiana por cada par distinto, con el contador de coincidencias subido en uno.
///
/// Los ids ya son enteros positivos por tipo; se deduplican y se ordenan, de modo que cada par sale
/// una sola vez y con `a < b` (el `CHECK` de la tabla). Con menos de dos ids no hace nada.
/// Atómica con un punto de guardado, como la sub-transacción de Node: todos los pares o ninguno.
/// Devuelve cuántos pares se escribieron.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla alguna escritura en SQLite; el punto de guardado deja entonces la
/// tabla sin cambios.
pub fn registrar_corecall(
    t: &mut Transaccion<'_>,
    ids: &[IdMemoria],
    ts: i64,
) -> Result<u64, ErrorAlmacen> {
    let mut ids: Vec<IdMemoria> = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    if ids.len() < 2 {
        return Ok(0);
    }
    t.anidada(|t| {
        let c = t.conexion();
        let mut pares = 0;
        for (i, a) in ids.iter().enumerate() {
            for b in &ids[i + 1..] {
                c.preparar(REGISTRAR_CORECALL)?.ejecutar(&[
                    &NumeroJs::from(*a),
                    &NumeroJs::from(*b),
                    &NumeroJs::from(ts),
                ])?;
                pares += 1;
            }
        }
        Ok(pares)
    })
}

/// Poda LTD del co-recall (`Graph.pruneCoRecall`, `Graph.js:335`, Fase 5 del Eje A): borra los
/// tags provisionales NO capturados, es decir, los pares con `cooccurrence_count = 1` cuya última
/// marca quedó fuera de la ventana de gracia (`dias_gracia` días antes de `ahora`). Los pares con
/// dos o más coincidencias son inmunes. Con `cooccurrence_count = 1`, `last_seen_at` ES la fecha
/// de creación del par (la tabla no tiene otra), de ahí que mida «nunca se reforzó y envejeció».
///
/// Es un lote offline y va SEPARADO del refresco de PMI a propósito: el simulacro de
/// `refresh-pmi` ejecuta el refresco fuera de su transacción de rollback, y una poda embebida
/// borraría de verdad en una simulación. Devuelve cuántos pares borró.
///
/// # Errors
///
/// [`ErrorAlmacen::Regla`] si `dias_gracia` es negativo, `NaN` o infinito (ver `corte_de_poda`);
/// los de SQLite.
pub fn podar_corecall(
    t: &mut Transaccion<'_>,
    dias_gracia: f64,
    ahora: i64,
) -> Result<u64, ErrorAlmacen> {
    // `graceDays * 24 * 60 * 60 * 1000` de izquierda a derecha (`Graph.js:336`): con días no
    // enteros, multiplicar por 86.400.000 de una vez podría redondear distinto.
    let corte = corte_de_poda(ahora, dias_gracia * 24.0 * 60.0 * 60.0 * 1000.0)?;
    Ok(t.conexion()
        .preparar(PODAR_CORECALL)?
        .ejecutar(&[&NumeroJs(corte)])?)
}
