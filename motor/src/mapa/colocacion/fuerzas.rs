//! Relajación por fuerzas: el lazo de pasos que lleva las posiciones de partida al equilibrio.
//!
//! Todas las fuerzas se acumulan ya divididas por la masa del nodo (grado + 1). Dividir la fuerza
//! total de cada nodo por un número positivo no cambia dónde está el equilibrio (fuerza nula),
//! solo el tamaño del paso: así un nodo muy conectado, que recibe fuerzas enormes, no salta más
//! que uno suelto, y la atracción por nodo queda acotada por 1 (los pesos son <= 1 y suman como
//! mucho el grado), lo que evita que el paso se pase de largo.

use super::arbol::Arbol;
use super::arranque::{self, Partida};
use super::{Ajustes, Colocacion, GrafoAcotado, Nodo, Punto, TOPE_COORDENADA};

/// Radio mínimo con el que se calcula la temperatura: con uno o ningún nodo, o todos en el
/// origen, el radio sería 0 y nada se movería.
pub(super) const RADIO_MINIMO: f64 = 1.0;

/// Radio cuadrático medio respecto al origen (la gravedad centra el mapa ahí): la escala del mapa
/// con la que se miden la temperatura y el desvío de un nodo nuevo. Robusto frente a un nodo
/// suelto lejano, al contrario que la caja. Nunca menor que [`RADIO_MINIMO`].
pub(super) fn radio(puntos: impl Iterator<Item = (f64, f64)>) -> f64 {
    let (mut suma, mut n) = (0.0, 0usize);
    for (x, y) in puntos {
        suma += x * x + y * y;
        n += 1;
    }
    if n == 0 {
        return RADIO_MINIMO;
    }
    (suma / n as f64).sqrt().max(RADIO_MINIMO)
}

/// Proyecto de cada nodo como índice compacto `0..grupos` (los índices que trae el nodo pueden
/// ser dispersos y grandes: no se reserva memoria por su valor). Devuelve el grupo de cada nodo y
/// cuántos grupos hay.
pub(super) fn grupos(nodos: &[Nodo]) -> (Vec<Option<usize>>, usize) {
    let mut distintos: Vec<usize> = nodos.iter().filter_map(|n| n.proyecto).collect();
    distintos.sort_unstable();
    distintos.dedup();
    let grupo = nodos
        .iter()
        .map(|n| n.proyecto.and_then(|p| distintos.binary_search(&p).ok()))
        .collect();
    (grupo, distintos.len())
}

/// Centro (media) de cada grupo, contando solo los nodos para los que `cuenta` es cierto. Un
/// grupo sin nodos contados queda en `None`.
pub(super) fn centros(
    xs: &[f64],
    ys: &[f64],
    grupo: &[Option<usize>],
    n_grupos: usize,
    cuenta: impl Fn(usize) -> bool,
) -> Vec<Option<(f64, f64)>> {
    let mut sumas = vec![(0.0, 0.0, 0usize); n_grupos];
    for (k, ((&x, &y), g)) in xs.iter().zip(ys).zip(grupo).enumerate() {
        if let Some(s) = g.and_then(|g| sumas.get_mut(g)) {
            if cuenta(k) {
                s.0 += x;
                s.1 += y;
                s.2 += 1;
            }
        }
    }
    sumas
        .into_iter()
        .map(|(sx, sy, c)| (c > 0).then(|| (sx / c as f64, sy / c as f64)))
        .collect()
}

/// ¿Es una posición utilizable? Finita y dentro de [`TOPE_COORDENADA`], para que los cuadrados de
/// las distancias no se desborden.
pub(super) fn sana(x: f64, y: f64) -> bool {
    x.is_finite() && y.is_finite() && x.abs() <= TOPE_COORDENADA && y.abs() <= TOPE_COORDENADA
}

/// Relaja `partida` durante `pasos` pasos y compone el resultado.
pub(super) fn relajar(
    grafo: &GrafoAcotado,
    partida: Partida,
    ajustes: &Ajustes,
    pasos: u32,
) -> Colocacion {
    let nodos = grafo.nodos();
    let pares = grafo.pares();
    let n = nodos.len();
    let Partida {
        mut xs,
        mut ys,
        temperaturas,
        mut contadores,
    } = partida;

    // Un par de peso 0 no atrae: tampoco cuenta como grado.
    let mut masa = vec![1.0; n];
    for par in pares.iter().filter(|p| p.peso > 0.0) {
        for k in [par.i, par.j] {
            if let Some(m) = masa.get_mut(k) {
                *m += 1.0;
            }
        }
    }
    let inversa: Vec<f64> = masa.iter().map(|m| 1.0 / m).collect();
    let (grupo, n_grupos) = grupos(nodos);
    let cohesion = ajustes.cohesion > 0.0 && n_grupos > 0;
    let apertura2 = ajustes.apertura * ajustes.apertura;

    let mut arbol = Arbol::default();
    let (mut ax, mut ay) = (vec![0.0; n], vec![0.0; n]);
    contadores.reiniciados += sanear(nodos, &mut xs, &mut ys, ajustes);

    for paso in 0..pasos {
        // Enfriamiento lineal: 1 en el primer paso, 1/pasos en el último.
        let enfriamiento = f64::from(pasos - paso) / f64::from(pasos);
        let escala = radio(xs.iter().copied().zip(ys.iter().copied()));

        // Repulsión (árbol) y gravedad lineal hacia el origen.
        arbol.construir(&xs, &ys, &masa);
        for (i, ((a_x, a_y), (&x, &y))) in ax
            .iter_mut()
            .zip(ay.iter_mut())
            .zip(xs.iter().zip(&ys))
            .enumerate()
        {
            let (rx, ry) = arbol.repulsion(i, &xs, &ys, &masa, apertura2);
            *a_x = ajustes.repulsion * rx - ajustes.gravedad * x;
            *a_y = ajustes.repulsion * ry - ajustes.gravedad * y;
        }

        // Atracción lineal por par, proporcional al peso.
        for par in pares {
            let (Some(&xi), Some(&yi), Some(&xj), Some(&yj)) =
                (xs.get(par.i), ys.get(par.i), xs.get(par.j), ys.get(par.j))
            else {
                continue;
            };
            let (fx, fy) = (par.peso * (xj - xi), par.peso * (yj - yi));
            if let (Some(a_x), Some(a_y), Some(&inv)) =
                (ax.get_mut(par.i), ay.get_mut(par.i), inversa.get(par.i))
            {
                *a_x += fx * inv;
                *a_y += fy * inv;
            }
            if let (Some(a_x), Some(a_y), Some(&inv)) =
                (ax.get_mut(par.j), ay.get_mut(par.j), inversa.get(par.j))
            {
                *a_x -= fx * inv;
                *a_y -= fy * inv;
            }
        }

        // Cohesión: cada nodo hacia el centro de los de su proyecto.
        if cohesion {
            let centro = centros(&xs, &ys, &grupo, n_grupos, |_| true);
            for (((a_x, a_y), (&x, &y)), g) in ax
                .iter_mut()
                .zip(ay.iter_mut())
                .zip(xs.iter().zip(&ys))
                .zip(&grupo)
            {
                if let Some((cx, cy)) = g.and_then(|g| centro.get(g).copied().flatten()) {
                    *a_x += ajustes.cohesion * (cx - x);
                    *a_y += ajustes.cohesion * (cy - y);
                }
            }
        }

        // Paso con tope de desplazamiento (la temperatura de cada nodo, enfriada).
        for (((x, y), (&dx, &dy)), &t) in xs
            .iter_mut()
            .zip(ys.iter_mut())
            .zip(ax.iter().zip(&ay))
            .zip(&temperaturas)
        {
            let tope = t * escala * enfriamiento;
            let largo2 = dx * dx + dy * dy;
            let s = if largo2 > tope * tope {
                tope / largo2.sqrt()
            } else {
                1.0
            };
            *x += dx * s;
            *y += dy * s;
        }
        contadores.reiniciados += sanear(nodos, &mut xs, &mut ys, ajustes);
    }

    let posiciones: Vec<Punto> = xs.iter().zip(&ys).map(|(&x, &y)| Punto { x, y }).collect();
    Colocacion {
        caja: caja(&posiciones),
        posiciones,
        contadores,
    }
}

/// Devuelve a su posición de partida todo nodo cuya posición no esté [`sana`], y cuenta cuántos.
/// Se aplica tras cada paso: un valor no finito que entrase en el árbol contaminaría el centro de
/// masas de sus celdas y, con él, a todos los demás nodos.
fn sanear(nodos: &[Nodo], xs: &mut [f64], ys: &mut [f64], ajustes: &Ajustes) -> usize {
    let mut reiniciados = 0;
    for ((nodo, x), y) in nodos.iter().zip(xs.iter_mut()).zip(ys.iter_mut()) {
        if !sana(*x, *y) {
            let p = arranque::partida(nodo.id, ajustes.radio_inicial);
            (*x, *y) = (p.x, p.y);
            reiniciados += 1;
        }
    }
    reiniciados
}

/// `[minX, minY, maxX, maxY]` de los puntos; ceros si no hay ninguno. Única definición de la caja:
/// la colocación la usa para su resultado y el mapa la pide (por la puerta de `colocacion`) cuando
/// sirve posiciones guardadas, que no pasan por una [`Colocacion`](super::Colocacion).
pub fn caja(puntos: &[Punto]) -> [f64; 4] {
    if puntos.is_empty() {
        return [0.0; 4];
    }
    puntos.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |[a, b, c, d], p| [a.min(p.x), b.min(p.y), c.max(p.x), d.max(p.y)],
    )
}
