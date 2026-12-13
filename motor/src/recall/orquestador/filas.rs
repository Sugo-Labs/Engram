//! Las filas con que trabaja el orquestador: el candidato del KNN con la similitud con la que
//! compite y la fila del pool ya puntuada, con los rasgos que piden las etapas (puntuar, piso
//! adaptativo, reordenado). Privado del orquestador.

use super::super::piso_adaptativo::{ConId, ConProximidad};
use super::super::puntuacion::{FilaPuntuable, Puntuacion};
use super::super::reordenado::Reordenable;
use crate::almacen::id::IdMemoria;
use crate::almacen::recuperacion::Candidato;

/// Candidato con la similitud con la que compite: la del KNN o, con blanqueo, la recalculada.
#[derive(Debug, Clone)]
pub(super) struct Competidor {
    pub(super) candidato: Candidato,
    pub(super) similitud: f64,
}

impl FilaPuntuable for Competidor {
    fn id(&self) -> IdMemoria {
        self.candidato.memoria.id
    }
    fn similitud_knn(&self) -> f64 {
        self.candidato.similitud()
    }
    fn similitud(&self) -> f64 {
        self.similitud
    }
    fn creada_ms(&self) -> i64 {
        self.candidato.memoria.created_at
    }
    fn ultimo_recall_ms(&self) -> Option<i64> {
        self.candidato.memoria.last_recalled_at
    }
    fn ultimo_uso_ms(&self) -> Option<i64> {
        self.candidato.memoria.last_useful_at
    }
    fn volatilidad(&self) -> Option<f64> {
        self.candidato.memoria.volatility
    }
    fn importancia(&self) -> Option<f64> {
        self.candidato.memoria.importance
    }
    fn utilidad(&self) -> Option<f64> {
        self.candidato.memoria.interaction_richness
    }
    fn topic(&self) -> Option<&str> {
        self.candidato.memoria.topic.as_deref()
    }
}

/// Fila del pool ya puntuada (el objeto de `mapped` en Node).
#[derive(Debug, Clone)]
pub(super) struct FilaDelPool {
    pub(super) c: Competidor,
    pub(super) p: Puntuacion,
}

impl ConId for FilaDelPool {
    fn id(&self) -> i64 {
        self.c.candidato.memoria.id.valor()
    }
}

impl ConProximidad for FilaDelPool {
    fn similitud(&self) -> f64 {
        self.c.similitud
    }
    fn sim_leccion(&self) -> Option<f64> {
        self.p.sim_leccion
    }
}

impl Reordenable for FilaDelPool {
    fn similitud(&self) -> f64 {
        self.c.similitud
    }
    fn puntuacion(&self) -> f64 {
        self.p.puntuacion
    }
    fn creada_ms(&self) -> i64 {
        self.c.candidato.memoria.created_at
    }
    fn actualizada_ms(&self) -> i64 {
        self.c.candidato.memoria.updated_at
    }
}
