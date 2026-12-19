//! Alineado rígido del tibio: devuelve el mapa recolocado al marco del mapa previo.
//!
//! Por qué existe: girar o trasladar el mapa entero no cambia su energía (la gravedad apunta al
//! origen desde todas partes), así que nada lo frena, y la aproximación del árbol deja una fuerza
//! neta mínima que, en tibio tras tibio, lo hacía girar poco a poco. Quitar el movimiento rígido
//! no altera la forma del mapa, solo lo devuelve a donde el usuario lo vio.
//!
//! Cómo: ajuste de Procrustes sin escala por el método de cuaterniones de Horn. El giro óptimo es
//! el vector propio del mayor valor propio de una matriz simétrica 4×4; se obtiene elevando la
//! matriz (desplazada para que sea semidefinida positiva) al cuadrado un número fijo de veces,
//! con solo suma, producto, división y raíz: determinista bit a bit y sin funciones
//! transcendentes (que cambian de bits entre bibliotecas del sistema).

use super::Punto;

/// Matriz 4×4 por filas.
type Matriz4 = [[f64; 4]; 4];

/// Veces que se eleva al cuadrado la matriz desplazada. Cada una eleva al cuadrado el cociente
/// entre el segundo valor propio y el primero, así que 64 vueltas separan hasta valores propios
/// casi iguales; cada vuelta son 64 productos, nada al lado de un paso de la colocación.
const CUADRADOS: usize = 64;

/// Norma por debajo de la cual una columna del proyector se considera nula (el proyector
/// normalizado tiene columnas de norma <= 1).
const COLUMNA_NULA: f64 = 1e-6;

/// Aplica a TODOS los puntos la traslación y el giro que mejor llevan los que tienen ancla de
/// vuelta a ella (mínimos cuadrados, sin escala). Devuelve si alineó: hace falta un mínimo de dos
/// anclas y datos finitos.
pub(super) fn alinear(posiciones: &mut [Punto], anclas: &[Option<Punto>]) -> bool {
    let (mut n, mut suma_a, mut suma_b) = (0usize, Punto::ORIGEN, Punto::ORIGEN);
    for (&b, ancla) in posiciones.iter().zip(anclas) {
        if let Some(a) = ancla {
            n += 1;
            suma_a += *a;
            suma_b += b;
        }
    }
    if n < 2 {
        return false;
    }
    let nf = n as f64;
    let (ca, cb) = (suma_a / nf, suma_b / nf);
    // Covarianza cruzada: s[f][c] = Σ q_f · p_c, con q lo de ahora y p el ancla, ambos centrados.
    let mut s = [[0.0; 3]; 3];
    for (&b, ancla) in posiciones.iter().zip(anclas) {
        if let Some(a) = ancla {
            let (q, p) = ((b - cb).coordenadas(), (*a - ca).coordenadas());
            for (fila, &qf) in s.iter_mut().zip(&q) {
                for (celda, &pc) in fila.iter_mut().zip(&p) {
                    *celda += qf * pc;
                }
            }
        }
    }
    let Some(giro) = giro_de(&s) else {
        return false;
    };
    for p in posiciones.iter_mut() {
        *p = ca + girar(&giro, *p - cb);
    }
    true
}

/// Matriz de giro (por filas) que lleva lo de ahora sobre lo previo, a partir de la covarianza
/// cruzada. `None` si los datos no dan un giro finito (todo en un punto, o no finitos).
fn giro_de(s: &[[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let [[sxx, sxy, sxz], [syx, syy, syz], [szx, szy, szz]] = *s;
    // La matriz simétrica de Horn: su vector propio del mayor valor propio es el cuaternión
    // (w, x, y, z) del giro óptimo.
    let n: Matriz4 = [
        [sxx + syy + szz, syz - szy, szx - sxz, sxy - syx],
        [syz - szy, sxx - syy - szz, sxy + syx, szx + sxz],
        [szx - sxz, sxy + syx, -sxx + syy - szz, syz + szy],
        [sxy - syx, szx + sxz, syz + szy, -sxx - syy + szz],
    ];
    let c = frobenius(&n);
    if !(c > 0.0 && c.is_finite()) {
        return None;
    }
    // Desplazada por su norma de Frobenius (>= el mayor valor propio en valor absoluto): todos
    // los valores propios quedan >= 0 y el mayor sigue siendo el mismo vector.
    let mut a = n;
    for (k, fila) in a.iter_mut().enumerate() {
        if let Some(d) = fila.get_mut(k) {
            *d += c;
        }
    }
    for _ in 0..CUADRADOS {
        let cuadrado = producto(&a, &a);
        let norma = frobenius(&cuadrado);
        if !(norma > 0.0 && norma.is_finite()) {
            return None;
        }
        a = cuadrado.map(|fila| fila.map(|v| v / norma));
    }
    // `a` es ya (casi) el proyector sobre el espacio del mayor valor propio. Su primera columna
    // es la proyección del cuaternión identidad: entre los giros óptimos (más de uno si las
    // anclas están alineadas), el más cercano a no girar. Si es nula, el giro óptimo es de media
    // vuelta y vale la columna más larga.
    let columna = |k: usize| a.map(|fila| fila.get(k).copied().unwrap_or(0.0));
    let largo = |v: &[f64; 4]| v.iter().map(|x| x * x).sum::<f64>().sqrt();
    let mut q = columna(0);
    if largo(&q) < COLUMNA_NULA {
        q = (1..4).map(columna).fold(
            q,
            |mejor, v| if largo(&v) > largo(&mejor) { v } else { mejor },
        );
    }
    let l = largo(&q);
    if !(l > 0.0 && l.is_finite()) {
        return None;
    }
    let [w, x, y, z] = q.map(|v| v / l);
    Some([
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ])
}

/// `r · v`.
fn girar(r: &[[f64; 3]; 3], v: Punto) -> Punto {
    let [f0, f1, f2] = r.map(|[a, b, c]| Punto::nuevo(a, b, c).escalar(v));
    Punto::nuevo(f0, f1, f2)
}

fn frobenius(m: &Matriz4) -> f64 {
    m.iter().flatten().map(|v| v * v).sum::<f64>().sqrt()
}

fn producto(a: &Matriz4, b: &Matriz4) -> Matriz4 {
    let mut r = [[0.0; 4]; 4];
    for (fila_r, fila_a) in r.iter_mut().zip(a) {
        for (c, celda) in fila_r.iter_mut().enumerate() {
            *celda = fila_a
                .iter()
                .zip(b)
                .map(|(&x, fila_b)| x * fila_b.get(c).copied().unwrap_or(0.0))
                .sum();
        }
    }
    r
}

#[cfg(test)]
mod pruebas {
    use super::*;

    /// Gira `v` con el cuaternión unitario `(w, x, y, z)` (fórmula independiente de la de arriba:
    /// `v + 2w(u×v) + 2u×(u×v)`).
    fn con_cuaternion([w, x, y, z]: [f64; 4], v: Punto) -> Punto {
        let u = Punto::nuevo(x, y, z);
        let cruz = |a: Punto, b: Punto| {
            Punto::nuevo(
                a.y * b.z - a.z * b.y,
                a.z * b.x - a.x * b.z,
                a.x * b.y - a.y * b.x,
            )
        };
        let t = cruz(u, v) * 2.0;
        v + t * w + cruz(u, t)
    }

    fn nube() -> Vec<Punto> {
        (0..40)
            .map(|k| {
                let k = k as f64;
                Punto::nuevo(k * 1.7 % 13.0, k * 3.1 % 7.0 - 3.0, k * 0.37 % 5.0)
            })
            .collect()
    }

    #[test]
    fn deshace_un_giro_y_una_traslacion_cualesquiera() {
        let previa = nube();
        let anclas: Vec<Option<Punto>> = previa.iter().copied().map(Some).collect();
        // Giro de unos 70 grados sobre un eje oblicuo y una traslación.
        let (w, eje) = (0.82_f64, Punto::nuevo(0.3, -0.5, 0.6));
        let e = eje / eje.norma() * (1.0 - w * w).sqrt();
        let q = [w, e.x, e.y, e.z];
        let mut ahora: Vec<Punto> = previa
            .iter()
            .map(|&p| con_cuaternion(q, p) + Punto::nuevo(5.0, -2.0, 9.0))
            .collect();
        assert!(alinear(&mut ahora, &anclas));
        for (a, b) in ahora.iter().zip(&previa) {
            assert!(a.distancia(*b) < 1e-9, "{a:?} frente a {b:?}");
        }
    }

    #[test]
    fn sin_movimiento_no_mueve_nada() {
        let previa = nube();
        let anclas: Vec<Option<Punto>> = previa.iter().copied().map(Some).collect();
        let mut ahora = previa.clone();
        assert!(alinear(&mut ahora, &anclas));
        for (a, b) in ahora.iter().zip(&previa) {
            assert!(a.distancia(*b) < 1e-12);
        }
    }

    #[test]
    fn con_anclas_en_linea_no_gira_alrededor_de_ella() {
        // Dos anclas fijan el eje pero no el giro alrededor de él: se elige el de menor giro, así
        // que el resto de puntos no da vueltas.
        let anclas = [
            Some(Punto::nuevo(0.0, 0.0, 0.0)),
            Some(Punto::nuevo(1.0, 0.0, 0.0)),
            None,
        ];
        let mut ahora = [
            Punto::nuevo(0.0, 0.0, 0.0),
            Punto::nuevo(1.0, 0.0, 0.0),
            Punto::nuevo(0.5, 2.0, 1.0),
        ];
        assert!(alinear(&mut ahora, &anclas));
        assert!(ahora[2].distancia(Punto::nuevo(0.5, 2.0, 1.0)) < 1e-9);
    }

    #[test]
    fn con_menos_de_dos_anclas_o_todo_en_un_punto_no_alinea() {
        let mut ahora = [Punto::nuevo(1.0, 2.0, 3.0), Punto::nuevo(4.0, 5.0, 6.0)];
        assert!(!alinear(&mut ahora, &[Some(Punto::ORIGEN), None]));
        let p = Punto::nuevo(1.0, 1.0, 1.0);
        let mut juntos = [p, p];
        assert!(!alinear(&mut juntos, &[Some(p), Some(p)]));
    }
}
