//! Posiciones de partida: la de cada nodo por su id (frío) y la de un mapa ya guardado (tibio).

use super::fuerzas::{centros, grupos, radio, sana};
use super::{Ajustes, Contadores, GrafoAcotado, PosicionPrevia, Punto};
use crate::almacen::IdMemoria;
use crate::azar::Azar;

/// Sal de la semilla de la posición de partida: separa esta secuencia de cualquier otra sembrada
/// con el mismo id.
const SAL_PARTIDA: u64 = 0x4D41_5041_5041_5254;

/// Sal de la semilla del desvío de un nodo nuevo.
const SAL_DESVIO: u64 = 0x4D41_5041_4445_5356;

/// Desvío máximo de un nodo nuevo respecto al centro donde entra, como fracción del radio del
/// mapa. Pequeño, pero lo bastante para que dos nuevos con los mismos vecinos no coincidan.
const DESVIO_NUEVO: f64 = 0.01;

/// Estado de partida de una relajación.
pub(super) struct Partida {
    pub(super) xs: Vec<f64>,
    pub(super) ys: Vec<f64>,
    /// Temperatura de cada nodo (fracción del radio del mapa que puede moverse en el primer paso).
    pub(super) temperaturas: Vec<f64>,
    /// Posición previa de cada nodo que ya estaba en el mapa (solo en tibio): su ancla.
    pub(super) anclas: Vec<Option<Punto>>,
    pub(super) contadores: Contadores,
}

/// Par de reales en `[-1, 1)` de la secuencia sembrada con `id` y `sal`.
fn sembrado(id: IdMemoria, sal: u64) -> (f64, f64) {
    // El id es >= 1: su valor cabe en u64 tal cual.
    let mut azar = Azar::nuevo(id.valor() as u64 ^ sal);
    (2.0 * azar.real() - 1.0, 2.0 * azar.real() - 1.0)
}

/// Posición de partida del nodo `id`: uniforme en el cuadrado de semilado `radio`, sembrada solo
/// con su id (no depende de qué otros nodos haya).
pub(super) fn partida(id: IdMemoria, radio: f64) -> Punto {
    let (u, v) = sembrado(id, SAL_PARTIDA);
    Punto {
        x: u * radio,
        y: v * radio,
    }
}

/// Partida en frío: cada nodo en su posición sembrada, todos con la temperatura de frío.
pub(super) fn en_frio(grafo: &GrafoAcotado, ajustes: &Ajustes) -> Partida {
    let (xs, ys) = grafo
        .nodos()
        .iter()
        .map(|nodo| {
            let p = partida(nodo.id, ajustes.radio_inicial);
            (p.x, p.y)
        })
        .unzip();
    Partida {
        xs,
        ys,
        temperaturas: vec![ajustes.temperatura_frio; grafo.nodos().len()],
        anclas: vec![None; grafo.nodos().len()],
        contadores: Contadores::default(),
    }
}

/// Partida en tibio. Un nodo con posición previa válida sale de ella con la temperatura de tibio.
/// Uno nuevo entra, con la temperatura de frío y por este orden: en el centro de sus vecinos con
/// posición previa ponderado por el peso del par; si no tiene, en el centro de los de su proyecto
/// con posición previa; si tampoco, en su posición de partida. En los dos primeros casos con un
/// desvío sembrado por su id.
pub(super) fn en_tibio(
    grafo: &GrafoAcotado,
    previas: &[PosicionPrevia],
    ajustes: &Ajustes,
) -> Partida {
    let nodos = grafo.nodos();
    let n = nodos.len();
    let mut contadores = Contadores::default();

    let mut validas: Vec<PosicionPrevia> = previas
        .iter()
        .filter(|p| sana(p.punto.x, p.punto.y))
        .copied()
        .collect();
    contadores.previas_descartadas = previas.len() - validas.len();
    // Orden estable: con un id repetido, la primera aparición queda delante y es la que vale.
    validas.sort_by_key(|p| p.id);

    let previa: Vec<Option<Punto>> = nodos
        .iter()
        .map(|nodo| {
            let k = validas.partition_point(|p| p.id < nodo.id);
            validas.get(k).filter(|p| p.id == nodo.id).map(|p| p.punto)
        })
        .collect();
    let colocado: Vec<bool> = previa.iter().map(Option::is_some).collect();
    let mut xs: Vec<f64> = previa.iter().map(|p| p.map_or(0.0, |p| p.x)).collect();
    let mut ys: Vec<f64> = previa.iter().map(|p| p.map_or(0.0, |p| p.y)).collect();

    // Centro ponderado de los vecinos ya colocados de cada nodo nuevo (una pasada por los pares).
    let mut vecinos = vec![(0.0, 0.0, 0.0); n];
    for par in grafo.pares().iter().filter(|p| p.peso > 0.0) {
        for (nuevo, viejo) in [(par.i, par.j), (par.j, par.i)] {
            let (Some(false), Some(true)) = (colocado.get(nuevo), colocado.get(viejo)) else {
                continue;
            };
            let (Some(&x), Some(&y), Some(v)) =
                (xs.get(viejo), ys.get(viejo), vecinos.get_mut(nuevo))
            else {
                continue;
            };
            v.0 += par.peso * x;
            v.1 += par.peso * y;
            v.2 += par.peso;
        }
    }

    let (grupo, n_grupos) = grupos(nodos);
    let centro = centros(&xs, &ys, &grupo, n_grupos, |k| {
        if colocado.get(k).copied().unwrap_or(false) {
            1.0
        } else {
            0.0
        }
    });
    let escala = radio(
        xs.iter()
            .zip(&ys)
            .zip(&colocado)
            .filter(|(_, &c)| c)
            .map(|((&x, &y), _)| (x, y)),
    );

    let mut temperaturas = vec![ajustes.temperatura_tibio; n];
    for (k, nodo) in nodos.iter().enumerate() {
        if colocado.get(k).copied().unwrap_or(true) {
            continue;
        }
        contadores.nuevos += 1;
        let de_vecinos = vecinos
            .get(k)
            .filter(|v| v.2 > 0.0)
            .map(|v| (v.0 / v.2, v.1 / v.2));
        let de_proyecto = || {
            grupo
                .get(k)
                .copied()
                .flatten()
                .and_then(|g| centro.get(g).copied().flatten())
        };
        let punto = match de_vecinos.or_else(de_proyecto) {
            Some((cx, cy)) => {
                let (u, v) = sembrado(nodo.id, SAL_DESVIO);
                Punto {
                    x: cx + u * DESVIO_NUEVO * escala,
                    y: cy + v * DESVIO_NUEVO * escala,
                }
            }
            None => partida(nodo.id, ajustes.radio_inicial),
        };
        if let (Some(x), Some(y), Some(t)) = (xs.get_mut(k), ys.get_mut(k), temperaturas.get_mut(k))
        {
            (*x, *y, *t) = (punto.x, punto.y, ajustes.temperatura_frio);
        }
    }

    Partida {
        xs,
        ys,
        temperaturas,
        anclas: previa,
        contadores,
    }
}
