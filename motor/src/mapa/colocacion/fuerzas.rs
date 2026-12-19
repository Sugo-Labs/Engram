//! Relajación por fuerzas: el lazo de pasos que lleva las posiciones de partida al equilibrio.
//!
//! Todas las fuerzas se acumulan ya divididas por la masa del nodo (grado + 1). Dividir la fuerza
//! total de cada nodo por un número positivo no cambia dónde está el equilibrio (fuerza nula),
//! solo el tamaño del paso: así un nodo muy conectado, que recibe fuerzas enormes, no salta más
//! que uno suelto, y la atracción por nodo queda acotada por 1 (los pesos son <= 1 y suman como
//! mucho el grado), lo que evita que el paso se pase de largo.

use super::alineado::alinear;
use super::arbol::Arbol;
use super::arranque::{self, Partida};
use super::{Ajustes, Colocacion, GrafoAcotado, Nodo, Punto, TOPE_COORDENADA};

/// Radio mínimo con el que se calcula la temperatura: con uno o ningún nodo, o todos en el
/// origen, el radio sería 0 y nada se movería.
pub(super) const RADIO_MINIMO: f64 = 1.0;

/// Radio cuadrático medio respecto al origen (la gravedad centra el mapa ahí): la escala del mapa
/// con la que se miden la temperatura y el desvío de un nodo nuevo. Robusto frente a un nodo
/// suelto lejano, al contrario que la caja. Nunca menor que [`RADIO_MINIMO`].
pub(super) fn radio(puntos: impl Iterator<Item = Punto>) -> f64 {
    let (mut suma, mut n) = (0.0, 0usize);
    for p in puntos {
        suma += p.norma2();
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

/// Centro de cada grupo como media ponderada por `peso(k)` (>= 0; un nodo de peso 0 no cuenta). Un
/// grupo sin peso queda en `None`.
pub(super) fn centros(
    posiciones: &[Punto],
    grupo: &[Option<usize>],
    n_grupos: usize,
    peso: impl Fn(usize) -> f64,
) -> Vec<Option<Punto>> {
    let mut sumas = vec![(Punto::ORIGEN, 0.0); n_grupos];
    for (k, (&p, g)) in posiciones.iter().zip(grupo).enumerate() {
        if let Some(s) = g.and_then(|g| sumas.get_mut(g)) {
            let w = peso(k);
            s.0 += p * w;
            s.1 += w;
        }
    }
    sumas
        .into_iter()
        .map(|(suma, w)| (w > 0.0).then(|| suma / w))
        .collect()
}

/// ¿Es una posición utilizable? Finita y dentro de [`TOPE_COORDENADA`], para que los cuadrados de
/// las distancias no se desborden.
pub(super) fn sana(p: Punto) -> bool {
    p.coordenadas()
        .iter()
        .all(|c| c.is_finite() && c.abs() <= TOPE_COORDENADA)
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
        mut posiciones,
        temperaturas,
        anclas,
        mut contadores,
    } = partida;
    let anclado = ajustes.anclaje > 0.0 && anclas.iter().any(Option::is_some);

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
    let mut aceleracion = vec![Punto::ORIGEN; n];
    let mut velocidad = vec![Punto::ORIGEN; n];
    contadores.reiniciados += sanear(nodos, &mut posiciones, ajustes);

    for paso in 0..pasos {
        // Enfriamiento lineal: 1 en el primer paso, 1/pasos en el último.
        let enfriamiento = f64::from(pasos - paso) / f64::from(pasos);
        let escala = radio(posiciones.iter().copied());

        // Repulsión (árbol) y gravedad lineal hacia el origen.
        arbol.construir(&posiciones, &masa);
        for (i, (a, &p)) in aceleracion.iter_mut().zip(&posiciones).enumerate() {
            let r = arbol.repulsion(i, &posiciones, &masa, apertura2);
            *a = r * ajustes.repulsion - p * ajustes.gravedad;
        }

        // Atracción lineal por par, proporcional al peso.
        for par in pares {
            let (Some(&pi), Some(&pj)) = (posiciones.get(par.i), posiciones.get(par.j)) else {
                continue;
            };
            let f = (pj - pi) * par.peso;
            if let (Some(a), Some(&inv)) = (aceleracion.get_mut(par.i), inversa.get(par.i)) {
                *a += f * inv;
            }
            if let (Some(a), Some(&inv)) = (aceleracion.get_mut(par.j), inversa.get(par.j)) {
                *a -= f * inv;
            }
        }

        // Cohesión: cada nodo hacia el centro de MASAS de su proyecto. La fuerza sobre un nodo es
        // proporcional a su masa, así que el centro tiene que estar ponderado por masa: con la
        // media simple la suma de fuerzas de un proyecto no es nula y el mapa entero gira y se
        // traslada sin parar (medido con el corpus real: 3,5 grados por recolocación en tibio
        // SIN ningún cambio en el grafo). Ponderado, la cohesión es la de un potencial y no
        // empuja ni gira el conjunto.
        if cohesion {
            let centro = centros(&posiciones, &grupo, n_grupos, |k| {
                masa.get(k).copied().unwrap_or(0.0)
            });
            for ((a, &p), g) in aceleracion.iter_mut().zip(&posiciones).zip(&grupo) {
                if let Some(c) = g.and_then(|g| centro.get(g).copied().flatten()) {
                    *a += (c - p) * ajustes.cohesion;
                }
            }
        }

        // Ancla (solo en tibio): cada nodo que ya estaba, hacia su posición previa.
        if anclado {
            for ((a, &p), ancla) in aceleracion.iter_mut().zip(&posiciones).zip(&anclas) {
                if let Some(q) = ancla {
                    *a += (*q - p) * ajustes.anclaje;
                }
            }
        }

        // Paso con inercia y tope de desplazamiento (la temperatura de cada nodo, enfriada).
        for (((p, v), &a), &t) in posiciones
            .iter_mut()
            .zip(velocidad.iter_mut())
            .zip(&aceleracion)
            .zip(&temperaturas)
        {
            let delta = *v * ajustes.inercia + a;
            let tope = t * escala * enfriamiento;
            let largo2 = delta.norma2();
            let s = if largo2 > tope * tope {
                tope / largo2.sqrt()
            } else {
                1.0
            };
            // La velocidad que se guarda es la del paso ya recortado: el tope no deja que la
            // inercia acumule un empuje que no se ha dado.
            *v = delta * s;
            *p += *v;
        }
        contadores.reiniciados += sanear(nodos, &mut posiciones, ajustes);
    }
    if alinear(&mut posiciones, &anclas) {
        contadores.reiniciados += sanear(nodos, &mut posiciones, ajustes);
    }

    Colocacion {
        caja: caja(&posiciones),
        posiciones,
        contadores,
    }
}

/// Devuelve a su posición de partida todo nodo cuya posición no esté [`sana`], y cuenta cuántos.
/// Se aplica tras cada paso: un valor no finito que entrase en el árbol contaminaría el centro de
/// masas de sus celdas y, con él, a todos los demás nodos.
fn sanear(nodos: &[Nodo], posiciones: &mut [Punto], ajustes: &Ajustes) -> usize {
    let mut reiniciados = 0;
    for (nodo, p) in nodos.iter().zip(posiciones.iter_mut()) {
        if !sana(*p) {
            *p = arranque::partida(nodo.id, ajustes.radio_inicial);
            reiniciados += 1;
        }
    }
    reiniciados
}

/// `[minX, minY, minZ, maxX, maxY, maxZ]` de los puntos; ceros si no hay ninguno. Única
/// definición de la caja: la colocación la usa para su resultado y el mapa la pide (por la puerta
/// de `colocacion`) cuando sirve posiciones guardadas, que no pasan por una
/// [`Colocacion`](super::Colocacion).
pub fn caja(puntos: &[Punto]) -> [f64; 6] {
    if puntos.is_empty() {
        return [0.0; 6];
    }
    puntos.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |[x0, y0, z0, x1, y1, z1], p| {
            [
                x0.min(p.x),
                y0.min(p.y),
                z0.min(p.z),
                x1.max(p.x),
                y1.max(p.y),
                z1.max(p.z),
            ]
        },
    )
}
