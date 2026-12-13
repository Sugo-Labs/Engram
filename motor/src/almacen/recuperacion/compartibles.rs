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
//! etiquetas internas sin gobierno que NO salen del nodo (decisión del dueño, Spark #1018).
//!
//! Los filtros caen DESPUÉS de los `k` vecinos (paridad con Node, F-9): el llamador pide de más
//! para no quedarse corto si los más próximos no son compartibles.
//!
//! Puerta pública: [`vecinos_compartibles`] y [`FilaCompartible`].

use super::{comprobar_dimension, por_distancia};
use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::{definir_fila, ids_json};
use crate::almacen::transaccion::Lectura;
use crate::almacen::Espacio;
use crate::error::ErrorAlmacen;

/// Filas compartibles de un conjunto de ids (`HiveNode.matchLocal`, la parte del `WHERE` sobre
/// `memories`).
const FILAS: &str = "SELECT id, trigger, lesson, evidence, created_at FROM memories WHERE id IN (SELECT value FROM json_each(?1)) AND superseded_by IS NULL AND COALESCE(type,'memory') = 'memory' AND COALESCE(visibility,'private') IN ('team','public')";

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
