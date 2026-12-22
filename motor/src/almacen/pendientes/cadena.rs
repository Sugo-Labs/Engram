//! «Después de»: qué pendiente va detrás de cuál. Dueño único de la pregunta «¿a quién espera este?» y
//! de que nunca haya un círculo.
//!
//! `despues_de` se guarda al apuntarlo y NO se reescribe al cerrar el otro: así reabrirlo lo vuelve a
//! poner delante sin rastro que deshacer. De eso salen las dos reglas de aquí:
//!
//! - A quién espera ([`espera_de`]): al suyo si sigue vivo. Si se descartó y a su vez esperaba a otro,
//!   a ese otro. Si se hizo, o ya no existe, a nadie.
//! - El círculo se busca pasando también por los cerrados: si no, reabrir uno podría cerrarlo.
//!
//! Puerta pública: [`Dependiente`], [`Relevo`], [`relevos`] y, dentro del crate, `esperan_por`,
//! `exigir_anterior` y la expresión `espera_de`, que [`super::listar_pendientes`] deja en
//! `Pendiente::esperando_a`.

use super::cierre::Cierre;
use crate::almacen::esquema::tiene_vida_de_pendientes;
use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::{definir_fila, tipo_pendiente, CampoFila};
use crate::almacen::transaccion::Lectura;
use crate::error::ErrorAlmacen;

/// Eslabones que se recorren buscando un círculo.
const CADENA_MAX: usize = 100;

/// Los eslabones que hay delante de una fila de `pendientes_estado`: el suyo y, mientras sean
/// descartados, los de estos. El tope es por si alguien escribiera un círculo a mano.
macro_rules! cadena_de {
    () => {
        "WITH RECURSIVE cadena(id, n) AS (SELECT despues_de, 0 UNION ALL SELECT k.despues_de, cadena.n + 1 FROM cadena JOIN pendientes_cerradas k ON k.id = cadena.id WHERE k.cierre = 'descartado' AND cadena.n < 100) "
    };
}

/// Expresión SQL con el id del pendiente vivo al que espera una fila de `pendientes_estado`, o NULL.
macro_rules! espera_de {
    () => {
        concat!(
            "(",
            $crate::almacen::pendientes::cadena::cadena_de!(),
            "SELECT o.id FROM cadena JOIN memories o ON o.id = cadena.id WHERE o.type = '",
            $crate::almacen::modelo::tipo_pendiente!(),
            "' AND o.superseded_by IS NULL LIMIT 1)"
        )
    };
}
pub(super) use {cadena_de, espera_de};

const ESPERAN_POR: &str = concat!("SELECT id, trigger, condicion FROM pendientes_estado JOIN memories ON id = memory_id WHERE despues_de IS NOT NULL AND type = '", tipo_pendiente!(), "' AND superseded_by IS NULL AND ", espera_de!(), " = ?1 ORDER BY id");
/// Lo que liberó a cada uno es el último cierre de su cadena, esté donde esté en ella.
const RELEVOS: &str = concat!("SELECT memory_id, anterior, c.cierre FROM (SELECT memory_id, dicha_en, (", cadena_de!(), "SELECT k.id FROM cadena JOIN pendientes_cerradas k ON k.id = cadena.id ORDER BY k.cerrada_en DESC, cadena.n LIMIT 1) AS anterior FROM pendientes_estado WHERE despues_de IS NOT NULL AND ", espera_de!(), " IS NULL) JOIN pendientes_cerradas c ON c.id = anterior JOIN memories m ON m.id = memory_id WHERE m.type = '", tipo_pendiente!(), "' AND m.superseded_by IS NULL AND (dicha_en IS NULL OR c.cerrada_en > dicha_en) ORDER BY memory_id");
const LO_QUE_FALTA: &str = concat!(
    "SELECT condicion, ",
    espera_de!(),
    " AS esperando_a FROM pendientes_estado WHERE memory_id = ?1"
);
const ANTERIOR: &str = "SELECT despues_de FROM pendientes_estado WHERE memory_id = ?1 UNION ALL SELECT despues_de FROM pendientes_cerradas WHERE id = ?1";
const ES_ENCARGO_VIVO: &str = concat!(
    "SELECT 1 FROM memories WHERE id = ?1 AND type = '",
    tipo_pendiente!(),
    "' AND superseded_by IS NULL AND COALESCE(wake_origin, '') <> 'limite'"
);

definir_fila! {
    solo_lectura
    /// Un pendiente vivo que va después de otro.
    Dependiente {
        id: IdMemoria = "id",
        trigger: String = "trigger",
        condicion: Option<String> = "condicion",
    }
}

definir_fila! {
    solo_lectura
    /// Un pendiente que ya toca porque se cerró aquel al que esperaba.
    Relevo {
        id: IdMemoria = "memory_id",
        /// El que se cerró.
        anterior: IdMemoria = "anterior",
        /// Si se descartó, quizá este ya no tenga sentido.
        cierre: Cierre = "cierre",
    }
}

definir_fila! {
    /// Qué tiene que pasar antes de que toque un pendiente vivo.
    LoQueFalta {
        /// La condición con la que se apuntó.
        condicion: Option<String> = "condicion",
        /// El que tiene delante.
        esperando_a: Option<IdMemoria> = "esperando_a",
    }
}

/// Lo que falta para que toque `id`. `None` si no tiene estado propio o la base está sin migrar.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub(crate) fn lo_que_falta(
    l: &Lectura<'_>,
    id: IdMemoria,
) -> Result<Option<LoQueFalta>, ErrorAlmacen> {
    if !tiene_vida_de_pendientes(l.conexion())? {
        return Ok(None);
    }
    Ok(l.conexion()
        .preparar(LO_QUE_FALTA)?
        .una(&[&id], LoQueFalta::de_fila)?)
}

/// Los pendientes vivos que esperan a `id`, directamente o a través de otros descartados.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub(crate) fn esperan_por(
    l: &Lectura<'_>,
    id: IdMemoria,
) -> Result<Vec<Dependiente>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(ESPERAN_POR)?
        .filas(&[&id], Dependiente::de_fila)?)
}

/// Los vivos que ya no esperan a nadie porque se cerró el que tenían delante DESPUÉS de la última vez
/// que se dijeron (o no se han dicho nunca). Vacía en una base sin migrar.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn relevos(l: &Lectura<'_>) -> Result<Vec<Relevo>, ErrorAlmacen> {
    if !tiene_vida_de_pendientes(l.conexion())? {
        return Ok(Vec::new());
    }
    Ok(l.conexion()
        .preparar(RELEVOS)?
        .filas(&[], Relevo::de_fila)?)
}

/// ¿Puede `id` ir después de `anterior`? Tiene que ser un encargo vivo, no él mismo, y no llevar de
/// vuelta a él: en un círculo ninguno tocaría nunca. `id` es `None` en un alta, que nadie apunta aún.
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla con el motivo; también si falla la lectura en SQLite.
pub(crate) fn exigir_anterior(
    l: &Lectura<'_>,
    id: Option<IdMemoria>,
    anterior: IdMemoria,
) -> Result<(), ErrorAlmacen> {
    if id == Some(anterior) {
        return Err(ErrorAlmacen::regla(
            "un pendiente no puede ir después de sí mismo",
        ));
    }
    let vivo = l
        .conexion()
        .preparar(ES_ENCARGO_VIVO)?
        .una(&[&anterior], |_| Ok(()))?;
    if vivo.is_none() {
        return Err(ErrorAlmacen::regla(format!(
            "no hay ningún pendiente vivo #{anterior} después del que ir"
        )));
    }
    match id {
        Some(id) if cierra_circulo(l, id, anterior)? => Err(ErrorAlmacen::regla(format!(
            "#{anterior} ya va después de #{id}: sería un círculo"
        ))),
        _ => Ok(()),
    }
}

/// Siguiendo «después de» desde `anterior`, vivos y cerrados, ¿se llega a `id`? Una cadena más larga
/// que el tope cuenta como círculo: es lo prudente.
fn cierra_circulo(
    l: &Lectura<'_>,
    id: IdMemoria,
    anterior: IdMemoria,
) -> Result<bool, ErrorAlmacen> {
    let mut actual = anterior;
    for _ in 0..CADENA_MAX {
        if actual == id {
            return Ok(true);
        }
        let siguiente = l
            .conexion()
            .preparar(ANTERIOR)?
            .una(&[&actual], |f| Option::<IdMemoria>::leer(f, 0))?
            .flatten();
        match siguiente {
            Some(s) => actual = s,
            None => return Ok(false),
        }
    }
    Ok(true)
}
