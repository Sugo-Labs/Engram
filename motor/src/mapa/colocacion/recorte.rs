//! Regla de recorte: qué nodos y pares se quedan cuando el grafo supera los topes.

use super::{Nodo, Par, Recorte};

/// Se queda con los `tope_nodos` nodos de mayor importancia (a igualdad, id menor) y, entre los
/// pares con los dos extremos dentro, con los `tope_pares` más pesados (a igualdad, posiciones
/// menores). Los nodos que quedan conservan su orden por id y los pares se reindexan a ellos; la
/// reindexación es creciente, así que `i < j` se mantiene.
///
/// Recibe una entrada ya validada (importancias y pesos finitos, `i < j < nodos.len()`).
pub(super) fn recortar(
    nodos: Vec<Nodo>,
    pares: Vec<Par>,
    tope_nodos: usize,
    tope_pares: usize,
) -> (Vec<Nodo>, Vec<Par>, Recorte) {
    let (nodos_antes, pares_antes) = (nodos.len(), pares.len());
    if nodos_antes <= tope_nodos && pares_antes <= tope_pares {
        return (nodos, pares, Recorte::default());
    }

    let (nodos, pares) = if nodos_antes > tope_nodos {
        let mut orden: Vec<(f64, _, usize)> = nodos
            .iter()
            .enumerate()
            .map(|(k, nodo)| (nodo.importancia, nodo.id, k))
            .collect();
        // Orden total (importancia descendente, id ascendente; los ids son únicos): el resultado
        // no depende del algoritmo de ordenación.
        orden.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut queda = vec![false; nodos_antes];
        for &(_, _, k) in orden.iter().take(tope_nodos) {
            if let Some(q) = queda.get_mut(k) {
                *q = true;
            }
        }
        let mut nuevo_indice = vec![None; nodos_antes];
        let mut quedan = Vec::with_capacity(tope_nodos);
        for ((nodo, &q), nuevo) in nodos.into_iter().zip(&queda).zip(&mut nuevo_indice) {
            if q {
                *nuevo = Some(quedan.len());
                quedan.push(nodo);
            }
        }
        let pares = pares
            .into_iter()
            .filter_map(|par| {
                Some(Par {
                    i: nuevo_indice.get(par.i).copied().flatten()?,
                    j: nuevo_indice.get(par.j).copied().flatten()?,
                    peso: par.peso,
                })
            })
            .collect();
        (quedan, pares)
    } else {
        (nodos, pares)
    };

    let pares = if pares.len() > tope_pares {
        let mut orden: Vec<(usize, Par)> = pares.into_iter().enumerate().collect();
        // Peso descendente y, a igualdad, posiciones y orden de llegada: orden total.
        orden.sort_unstable_by(|(ka, a), (kb, b)| {
            b.peso
                .total_cmp(&a.peso)
                .then((a.i, a.j, ka).cmp(&(b.i, b.j, kb)))
        });
        orden.truncate(tope_pares);
        // Los que quedan vuelven a su orden de llegada: un grafo recortado se recorre igual que
        // uno sin recortar.
        orden.sort_unstable_by_key(|&(k, _)| k);
        orden.into_iter().map(|(_, par)| par).collect()
    } else {
        pares
    };

    let recorte = Recorte {
        nodos_descartados: nodos_antes - nodos.len(),
        pares_descartados: pares_antes - pares.len(),
    };
    (nodos, pares, recorte)
}
