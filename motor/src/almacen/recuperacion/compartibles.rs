//! Candidatos COMPARTIBLES con la colmena (el SQL del gate de `HiveNode.matchLocal`,
//! `src/hive-node.js`): los vecinos de la pregunta en el espacio de trigger que el nodo puede
//! ofrecer a otro.
//!
//! El gate es de lista blanca y fail-closed ante lo anómalo: solo Sparks activos (`superseded_by
//! IS NULL`), de verdad (`type = 'memory'`: las preferencias, pendientes y handoffs JAMÁS salen) y
//! con `visibility` en `team` o `public`. El `COALESCE(..., 'private')` hace que un valor ausente o
//! corrupto NO salga. La visibilidad por defecto es `team` (open-by-default, decisión del dueño
//! 2026-07-07); la audiencia la delimita el bróker, no este gate.
//!
//! Solo se leen las columnas que viajan en la entrega: `topic`, `sector` y `project_scope` son
//! etiquetas internas sin gobierno que NO salen del nodo (decisión del dueño).
//!
//! Los filtros caen DESPUÉS de los `k` vecinos (paridad con Node, F-9): el llamador pide de más
//! para no quedarse corto si los más próximos no son compartibles.
//!
//! El gate se escribe una vez, en los fragmentos `sql_visible` y `sql_compartible`: el recuento, la
//! herencia de «privado» y la lista de `verificar` usan el mismo texto y no pueden discrepar de lo
//! que se sirve.
//!
//! Puerta pública: [`vecinos_compartibles`] y [`FilaCompartible`].

use super::{comprobar_dimension, por_distancia};
use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::{definir_fila, ids_json};
use crate::almacen::transaccion::Lectura;
use crate::almacen::Espacio;
use crate::error::ErrorAlmacen;

/// Un valor de `visibility` que sale del nodo; ausente o desconocido cuenta como privado.
macro_rules! sql_visible {
    () => {
        "COALESCE(visibility,'private') IN ('team','public')"
    };
}
pub(in crate::almacen) use sql_visible;

/// El gate entero: un Spark activo, de verdad y visible.
macro_rules! sql_compartible {
    () => {
        concat!(
            "superseded_by IS NULL AND COALESCE(type,'memory') = 'memory' AND ",
            $crate::almacen::recuperacion::sql_visible!()
        )
    };
}
pub(in crate::almacen) use sql_compartible;

/// Filas compartibles de un conjunto de ids (`HiveNode.matchLocal`, la parte del `WHERE` sobre
/// `memories`).
const FILAS: &str = concat!(
    "SELECT id, trigger, lesson, evidence, created_at FROM memories WHERE id IN (SELECT value FROM json_each(?1)) AND ",
    sql_compartible!()
);

definir_fila! {
    solo_lectura
    /// Lo que viaja de un Spark compartible: solo experiencia y metadatos de tránsito.
    FilaCompartible {
        id: IdMemoria = "id",
        trigger: String = "trigger",
        lesson: String = "lesson",
        evidence: Option<String> = "evidence",
        created_at: i64 = "created_at",
    }
}

/// Los `k` vecinos más próximos de `consulta` en el espacio de trigger que pasan el gate de
/// compartición, por distancia (empates por id: DA-1), cada uno con su distancia `f32` exacta.
///
/// # Errors
/// [`ErrorAlmacen`] si la consulta no tiene la dimensión del corpus (con el mensaje de Node,
/// `hive.matchLocal: qEmbedding debe tener N dimensiones`) o si falla la lectura.
pub fn vecinos_compartibles(
    l: &Lectura<'_>,
    consulta: &[f32],
    k: usize,
) -> Result<Vec<(FilaCompartible, f32)>, ErrorAlmacen> {
    comprobar_dimension(l, consulta, "hive.matchLocal: qEmbedding")?;
    let vecinos = l.vecinos(Espacio::Trigger, consulta, k, None)?;
    if vecinos.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<IdMemoria> = vecinos.iter().map(|v| v.id).collect();
    let filas = l
        .conexion()
        .preparar(FILAS)?
        .filas(&[&ids_json(&ids)?], FilaCompartible::de_fila)?;
    Ok(por_distancia(
        &vecinos,
        filas.into_iter().map(|f| (f.id, f)).collect(),
    ))
}
