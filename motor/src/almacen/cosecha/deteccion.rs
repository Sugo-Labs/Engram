//! Detección de candidatos: lectura del corpus, descartes persistidos, guarda del slot único del
//! handoff y correcciones manuales del dueño. La clasificación por fila es de [`super::perfil`].

use std::collections::{HashMap, HashSet};

use super::perfil::{clasificar, parece_pendiente, proponer_handoff, proponer_pendiente, Fila};
use super::{Candidato, MotivoRetiro, Propuesta, PropuestaRetiro};
use crate::almacen::ciclo::predecesoras;
use crate::almacen::id::IdMemoria;
use crate::almacen::meta;
use crate::almacen::modelo::definir_fila;
use crate::almacen::pendientes::handoff::listar_handoffs;
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::error::ErrorAlmacen;
use crate::json::{escribir, leer, Valor};
use crate::vocabulario::clave_de_ambito;

/// Clave de `corpus_meta` con los ids descartados (lista JSON), el KV por corpus donde ya vive el
/// estado autorregulado del motor.
const CLAVE_DESCARTES: &str = "pending_harvest_skipped";

/// Memorias de experiencia vivas: `COALESCE(type, 'memory') = 'memory'` (el corpus real lleva
/// `memory` explícito en muchas filas y NULL en otras; un filtro por `IS NULL` daba 0 candidatos
/// sobre 20 reales, caso del fix de 2026-07-08).
const FILAS: &str = "SELECT id, trigger, lesson, topic, project_scope, created_at FROM memories WHERE COALESCE(type, 'memory') = 'memory' AND superseded_by IS NULL ORDER BY created_at ASC, id ASC";

definir_fila! {
    solo_lectura
    /// Una fila del corpus.
    Fila_ {
        id: IdMemoria = "id",
        trigger: String = "trigger",
        lesson: String = "lesson",
        topic: Option<String> = "topic",
        project_scope: Option<String> = "project_scope",
        created_at: i64 = "created_at",
    }
}

/// Corrección manual del dueño sobre el destino de un id (gana a la heurística y a la guarda del
/// slot: el juez es manual).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Correccion {
    /// `--como-pendiente`.
    Pendiente,
    /// `--como-handoff`: salta también la frontera fresco/rancio.
    Handoff,
}

/// Ids descartados con `--descartar`. Tolerante a un valor ausente o corrupto: conjunto vacío (la
/// detección no debe romperse por un descarte ilegible).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite. Un valor guardado ilegible no es error: da el
/// conjunto vacío.
pub fn descartados(l: &Lectura<'_>) -> Result<HashSet<i64>, ErrorAlmacen> {
    let crudo = meta::leer(l, CLAVE_DESCARTES)?;
    let Some(Valor::Lista(v)) = crudo.as_deref().and_then(|t| leer(t).ok()) else {
        return Ok(HashSet::new());
    };
    // `arr.map(Number)`: lo que no es número da NaN, que ningún id cumple; aquí se descarta.
    Ok(v.iter()
        .filter_map(Valor::como_numero)
        .filter(|n| n.fract() == 0.0)
        .map(|n| n as i64)
        .collect())
}

/// Añade ids al conjunto de descartes (unión idempotente con lo persistido, ordenada) y devuelve
/// el conjunto acumulado. El juicio «esto NO es una pendiente» es permanente, como una firma.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura o la escritura en SQLite, o no se puede serializar el
/// conjunto.
pub fn descartar(t: &mut Transaccion<'_>, ids: &[i64]) -> Result<Vec<i64>, ErrorAlmacen> {
    let mut conjunto = descartados(&t.lectura())?;
    conjunto.extend(ids.iter().copied().filter(|n| *n > 0));
    let mut todos: Vec<i64> = conjunto.into_iter().collect();
    todos.sort_unstable();
    let json = Valor::Lista(todos.iter().map(|n| Valor::Numero(*n as f64)).collect());
    let texto = escribir(&json).map_err(|e| ErrorAlmacen::regla(e.to_string()))?;
    meta::fijar(t, CLAVE_DESCARTES, &texto)?;
    Ok(todos)
}

fn fila_de(f: &Fila_) -> Fila<'_> {
    Fila {
        trigger: &f.trigger,
        lesson: &f.lesson,
        topic: f.topic.as_deref().unwrap_or(""),
        ambito: f.project_scope.as_deref(),
        creada: f.created_at,
    }
}

/// Detecta los candidatos: memorias de experiencia vivas que casan el perfil y no están
/// descartadas, cada una con su cadena y su propuesta ya pasada por la guarda del slot y por las
/// correcciones del dueño. `ahora` y `ttl_ms` (plazo del handoff) los fija quien llama.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura de las memorias, sus cadenas o la resolución del slot en
/// SQLite.
pub fn detectar(
    l: &Lectura<'_>,
    ahora: i64,
    ttl_ms: f64,
    correcciones: &HashMap<i64, Correccion>,
) -> Result<Vec<Candidato>, ErrorAlmacen> {
    let descartes = descartados(l)?;
    let filas = l.conexion().preparar(FILAS)?.filas(&[], Fila_::de_fila)?;
    let mut candidatos = Vec::new();
    for f in &filas {
        if descartes.contains(&f.id.valor()) || !parece_pendiente(&fila_de(f)) {
            continue;
        }
        candidatos.push(Candidato {
            id: f.id,
            trigger: f.trigger.clone(),
            lesson: f.lesson.clone(),
            topic: f.topic.clone(),
            ambito: f.project_scope.clone(),
            creada: f.created_at,
            cadena: predecesoras(l, f.id)?,
            propuesta: clasificar(&fila_de(f), ahora, ttl_ms),
        });
    }
    resolver_slot(l, &mut candidatos)?;
    if !correcciones.is_empty() {
        aplicar_correcciones(&mut candidatos, ahora, correcciones);
    }
    Ok(candidatos)
}

/// Pasa un candidato de handoff a retirada conservando la traza (señal y edad) para el informe.
fn degradar(c: &mut Candidato, motivo: MotivoRetiro) {
    if let Propuesta::Handoff(p) = &c.propuesta {
        c.propuesta = Propuesta::Retirar(PropuestaRetiro {
            motivo,
            senal: p.senal.clone(),
            edad_ms: p.edad_ms,
            ambito: p.ambito.clone(),
        });
    }
}

/// Guarda del SLOT ÚNICO. Necesita la visión del CONJUNTO y de los handoffs VIVOS, que la
/// clasificación por fila no tiene. El handoff es un slot único por proyecto con la última
/// escritura ganando: convertir varios candidatos del mismo proyecto los haría pisarse. Degrada de
/// handoff a retirada en dos casos: (1) varios candidatos comparten proyecto: solo el MÁS RECIENTE
/// queda; (2) el proyecto ya tiene un handoff vivo más reciente que el ganador: no se pisa estado
/// fresco con uno más viejo.
///
/// Agrupa por CLAVE normalizada y no por la cadena literal (fix 4.10.0): dos candidatos del mismo
/// proyecto en distinta caja («Proyecto-X»/«proyecto-x») caían en grupos distintos y los dos se
/// convertían, pero el slot casa normalizado y el segundo PISABA al primero: la cosecha destruía
/// trabajo que creía guardar. «Sin proyecto» es su propio grupo.
fn resolver_slot(l: &Lectura<'_>, candidatos: &mut [Candidato]) -> Result<(), ErrorAlmacen> {
    let mut por_proyecto: Vec<(Option<String>, Vec<usize>)> = Vec::new();
    for (i, c) in candidatos.iter().enumerate() {
        if !matches!(c.propuesta, Propuesta::Handoff(_)) {
            continue;
        }
        let clave = clave_de_ambito(c.ambito.as_deref());
        match por_proyecto.iter_mut().find(|(k, _)| *k == clave) {
            Some((_, v)) => v.push(i),
            None => por_proyecto.push((clave, vec![i])),
        }
    }
    if por_proyecto.is_empty() {
        return Ok(());
    }
    // Recencia del handoff VIVO de cada proyecto (la última escritura sube `updated_at`), por la
    // MISMA clave: así el casado es de una sola fuente y no un `IS` literal que no vería un vivo
    // guardado en otra caja.
    let mut vivo: HashMap<Option<String>, i64> = HashMap::new();
    for m in listar_handoffs(l, true)? {
        let e = vivo
            .entry(clave_de_ambito(m.project_scope.as_deref()))
            .or_insert(m.updated_at);
        *e = (*e).max(m.updated_at);
    }
    for (clave, mut grupo) in por_proyecto {
        // Orden estable por alta descendente: en un empate gana el primero visto.
        grupo.sort_by_key(|i| std::cmp::Reverse(candidatos[*i].creada));
        let ganador = grupo[0];
        for i in &grupo[1..] {
            degradar(&mut candidatos[*i], MotivoRetiro::Slot);
        }
        if vivo
            .get(&clave)
            .is_some_and(|v| *v > candidatos[ganador].creada)
        {
            degradar(&mut candidatos[ganador], MotivoRetiro::ViveMasFresco);
        }
    }
    Ok(())
}

/// Correcciones manuales: fuerzan el destino de un id, ganando a la heurística y a la guarda del
/// slot (el dueño corrige la heurística sin editar código).
fn aplicar_correcciones(
    candidatos: &mut [Candidato],
    ahora: i64,
    correcciones: &HashMap<i64, Correccion>,
) {
    for c in candidatos {
        let Some(forzado) = correcciones.get(&c.id.valor()) else {
            continue;
        };
        let senal = match &c.propuesta {
            Propuesta::Pendiente(p) => p.senal.clone(),
            Propuesta::Handoff(p) => p.senal.clone(),
            Propuesta::Retirar(p) => p.senal.clone(),
        };
        let fila = Fila {
            trigger: &c.trigger,
            lesson: &c.lesson,
            topic: c.topic.as_deref().unwrap_or(""),
            ambito: c.ambito.as_deref(),
            creada: c.creada,
        };
        c.propuesta = match forzado {
            Correccion::Pendiente => {
                let mut p = proponer_pendiente(&fila);
                p.senal = senal;
                p.forzada = true;
                Propuesta::Pendiente(p)
            }
            Correccion::Handoff => {
                let mut p = proponer_handoff(&fila, ahora.saturating_sub(c.creada) as f64);
                p.senal = senal;
                p.forzada = true;
                Propuesta::Handoff(p)
            }
        };
    }
}
