//! Búsqueda galopante del TimSort de V8 (`GallopLeft` y `GallopRight`): saltos exponenciales
//! desde una pista y búsqueda binaria en el último salto.

use super::Comparador;

/// `GallopLeft`: posición `k` de `[base, base + largo)` tal que `a[k - 1] < clave <= a[k]`,
/// galopando desde `base + pista` (la clave va ANTES de los iguales).
pub(super) fn galope_izquierda<T, F: FnMut(&T, &T) -> f64>(
    cmp: &mut Comparador<'_, T, F>,
    a: &[usize],
    clave: usize,
    base: usize,
    largo: usize,
    pista: usize,
) -> usize {
    let en = |d: isize| a[(base as isize + d) as usize];
    let (p, l) = (pista as isize, largo as isize);
    let (mut ultimo, mut desp) = (0_isize, 1_isize);
    if cmp.cmp(en(p), clave) < 0.0 {
        // a[pista] < clave: galope a la derecha hasta a[pista + ultimo] < clave <= a[pista + desp].
        let maximo = l - p;
        while desp < maximo {
            if cmp.cmp(en(p + desp), clave) >= 0.0 {
                break;
            }
            ultimo = desp;
            desp = desp.saturating_mul(2).saturating_add(1);
        }
        desp = desp.min(maximo);
        ultimo += p;
        desp += p;
    } else {
        // clave <= a[pista]: galope a la izquierda hasta a[pista - desp] < clave <= a[pista - ultimo].
        let maximo = p + 1;
        while desp < maximo {
            if cmp.cmp(en(p - desp), clave) < 0.0 {
                break;
            }
            ultimo = desp;
            desp = desp.saturating_mul(2).saturating_add(1);
        }
        desp = desp.min(maximo);
        let t = ultimo;
        ultimo = p - desp;
        desp = p - t;
    }
    // Búsqueda binaria con el invariante a[ultimo - 1] < clave <= a[desp].
    ultimo += 1;
    while ultimo < desp {
        let m = ultimo + ((desp - ultimo) >> 1);
        if cmp.cmp(en(m), clave) < 0.0 {
            ultimo = m + 1;
        } else {
            desp = m;
        }
    }
    desp as usize
}

/// `GallopRight`: posición `k` de `[base, base + largo)` tal que `a[k - 1] <= clave < a[k]`,
/// galopando desde `base + pista` (la clave va DESPUÉS de los iguales: estabilidad).
pub(super) fn galope_derecha<T, F: FnMut(&T, &T) -> f64>(
    cmp: &mut Comparador<'_, T, F>,
    a: &[usize],
    clave: usize,
    base: usize,
    largo: usize,
    pista: usize,
) -> usize {
    let en = |d: isize| a[(base as isize + d) as usize];
    let (p, l) = (pista as isize, largo as isize);
    let (mut ultimo, mut desp) = (0_isize, 1_isize);
    if cmp.cmp(clave, en(p)) < 0.0 {
        // clave < a[pista]: galope a la izquierda hasta a[pista - desp] <= clave < a[pista - ultimo].
        let maximo = p + 1;
        while desp < maximo {
            if cmp.cmp(clave, en(p - desp)) >= 0.0 {
                break;
            }
            ultimo = desp;
            desp = desp.saturating_mul(2).saturating_add(1);
        }
        desp = desp.min(maximo);
        let t = ultimo;
        ultimo = p - desp;
        desp = p - t;
    } else {
        // a[pista] <= clave: galope a la derecha hasta a[pista + ultimo] <= clave < a[pista + desp].
        let maximo = l - p;
        while desp < maximo {
            if cmp.cmp(clave, en(p + desp)) < 0.0 {
                break;
            }
            ultimo = desp;
            desp = desp.saturating_mul(2).saturating_add(1);
        }
        desp = desp.min(maximo);
        ultimo += p;
        desp += p;
    }
    // Búsqueda binaria con el invariante a[ultimo - 1] <= clave < a[desp].
    ultimo += 1;
    while ultimo < desp {
        let m = ultimo + ((desp - ultimo) >> 1);
        if cmp.cmp(clave, en(m)) < 0.0 {
            desp = m;
        } else {
            ultimo = m + 1;
        }
    }
    desp as usize
}
