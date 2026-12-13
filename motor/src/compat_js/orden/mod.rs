//! `Array.prototype.sort(comparador)` de V8, al paso: TimSort con galope, la misma secuencia de
//! comparaciones y el mismo resultado que Node, también con comparadores incoherentes.
//!
//! Por qué un porte y no `slice::sort_by`: con un comparador COHERENTE (un preorden total) toda
//! ordenación estable da el mismo resultado y bastaría `sort_by`. Pero los comparadores del recall
//! restan puntuaciones (`b.score - a.score`) y una puntuación `NaN` (pesos o constantes de entorno
//! con basura) da un comparador incoherente: la norma convierte el `NaN` en `+0` («iguales») y el
//! orden final pasa a depender de QUÉ pares compara el algoritmo. Para dar el mismo orden que Node
//! en esos casos hay que comparar los mismos pares en el mismo orden, es decir, el TimSort de
//! `third_party/v8/builtins/array-sort.tq` (a su vez porte del `listsort` de CPython). Además, la
//! interfaz de `sort_by` exige un orden total y un comparador incoherente puede abortarla.
//!
//! Qué se replica: tramos naturales (los descendentes estrictos se invierten), longitud mínima de
//! tramo, inserción binaria, pila de tramos con el invariante de V8, fusión baja y alta con galope
//! (`minGallop` arranca en 7 y se adapta) y el `SortCompare` de la norma (`NaN` vale `+0`). Lo que
//! no aplica al recall no se porta: huecos, `undefined` (van al final en V8) y comparadores con
//! efectos.
//!
//! Troceado por cometido: aquí la entrada, los tramos y la pila; `fusion`, las fusiones baja y
//! alta, y `galope`, la búsqueda galopante que usan.
//!
//! Puerta pública: [`orden_js`] y [`ordenar_js`].

mod fusion;
mod galope;

use galope::{galope_derecha, galope_izquierda};

/// Victorias seguidas a partir de las cuales se pasa a galopar (`kMinGallopWins`).
const GALOPE_MINIMO: usize = 7;

/// El comparador del usuario con la conversión de la norma: resultado `NaN` = `+0` (`SortCompare`).
struct Comparador<'a, T, F> {
    elementos: &'a [T],
    f: F,
}

impl<T, F: FnMut(&T, &T) -> f64> Comparador<'_, T, F> {
    /// Compara los elementos de índices `x` e `y` (índices de la lista ORIGINAL).
    fn cmp(&mut self, x: usize, y: usize) -> f64 {
        let v = (self.f)(&self.elementos[x], &self.elementos[y]);
        if v.is_nan() {
            0.0
        } else {
            v
        }
    }
}

/// Estado de una ordenación: la lista de trabajo (índices originales), la pila de tramos
/// pendientes `(base, longitud)` y el umbral de galope adaptativo.
struct Ordenacion<'a, T, F> {
    cmp: Comparador<'a, T, F>,
    trabajo: Vec<usize>,
    tramos: Vec<(usize, usize)>,
    min_galope: usize,
}

/// Permutación que deja `elementos` como los dejaría `elementos.sort(comparar)` en Node:
/// `orden[i]` es el índice original del elemento que queda en la posición `i`.
///
/// `comparar(a, b)` devuelve un número con la semántica de JavaScript: negativo si `a` va
/// antes, positivo si va después, cero (o `NaN`, que la norma trata como cero) si empatan.
pub fn orden_js<T, F: FnMut(&T, &T) -> f64>(elementos: &[T], comparar: F) -> Vec<usize> {
    let mut o = Ordenacion {
        cmp: Comparador {
            elementos,
            f: comparar,
        },
        trabajo: (0..elementos.len()).collect(),
        tramos: Vec::new(),
        min_galope: GALOPE_MINIMO,
    };
    if elementos.len() >= 2 {
        o.timsort();
    }
    o.trabajo
}

/// Ordena `v` en su sitio como `v.sort(comparar)` de Node (ver [`orden_js`]).
pub fn ordenar_js<T, F: FnMut(&T, &T) -> f64>(v: &mut Vec<T>, comparar: F) {
    let orden = orden_js(v, comparar);
    let mut huecos: Vec<Option<T>> = std::mem::take(v).into_iter().map(Some).collect();
    // `orden` es una permutación: cada hueco se toma exactamente una vez.
    v.extend(
        orden
            .into_iter()
            .filter_map(|i| huecos.get_mut(i).and_then(Option::take)),
    );
}

/// `ComputeMinRunLength`: `n` si es menor que 64; si no, un valor en `[32, 64]` tal que `n /
/// mínimo` sea (casi) una potencia de dos.
fn longitud_minima_de_tramo(mut n: usize) -> usize {
    let mut r = 0;
    while n >= 64 {
        r |= n & 1;
        n >>= 1;
    }
    n + r
}

/// Fin de una fusión: el resto de un tramo se copia tal cual (`Succeed`) o queda un único
/// elemento del otro tramo por colocar en el extremo (`CopyB`/`CopyA`).
enum FinDeFusion {
    Exito,
    UnoSuelto,
}

impl<T, F: FnMut(&T, &T) -> f64> Ordenacion<'_, T, F> {
    /// `ArrayTimSortImpl`.
    fn timsort(&mut self) {
        let n = self.trabajo.len();
        let minimo = longitud_minima_de_tramo(n);
        let mut bajo = 0;
        let mut restante = n;
        while restante != 0 {
            let mut largo = self.contar_y_hacer_tramo(bajo, bajo + restante);
            if largo < minimo {
                let forzado = minimo.min(restante);
                self.insercion_binaria(bajo, bajo + largo, bajo + forzado);
                largo = forzado;
            }
            self.tramos.push((bajo, largo));
            self.fusionar_hasta_invariante();
            bajo += largo;
            restante -= largo;
        }
        self.fusionar_todo();
    }

    /// `CountAndMakeRun`: longitud del tramo natural que empieza en `bajo`; un tramo
    /// DESCENDENTE ESTRICTO se invierte en su sitio (estrictez = estabilidad).
    fn contar_y_hacer_tramo(&mut self, bajo: usize, alto: usize) -> usize {
        let siguiente = bajo + 1;
        if siguiente == alto {
            return 1;
        }
        let mut largo = 2;
        let mut previo = self.trabajo[siguiente];
        let descendente = self.cmp.cmp(previo, self.trabajo[bajo]) < 0.0;
        for idx in (siguiente + 1)..alto {
            let actual = self.trabajo[idx];
            let orden = self.cmp.cmp(actual, previo);
            let corta = if descendente {
                orden >= 0.0
            } else {
                orden < 0.0
            };
            if corta {
                break;
            }
            previo = actual;
            largo += 1;
        }
        if descendente {
            self.trabajo[bajo..bajo + largo].reverse();
        }
        largo
    }

    /// `BinaryInsertionSort`: `[bajo, inicio)` ya está ordenado; inserta `[inicio, alto)`.
    fn insercion_binaria(&mut self, bajo: usize, inicio: usize, alto: usize) {
        let mut actual = if bajo == inicio { inicio + 1 } else { inicio };
        while actual < alto {
            let pivote = self.trabajo[actual];
            let (mut izq, mut der) = (bajo, actual);
            while izq < der {
                let medio = izq + ((der - izq) >> 1);
                if self.cmp.cmp(pivote, self.trabajo[medio]) < 0.0 {
                    der = medio;
                } else {
                    izq = medio + 1;
                }
            }
            self.trabajo.copy_within(izq..actual, izq + 1);
            self.trabajo[izq] = pivote;
            actual += 1;
        }
    }

    fn largo(&self, n: usize) -> usize {
        self.tramos[n].1
    }

    /// `RunInvariantEstablished`: `largo(n - 2) > largo(n - 1) + largo(n)`.
    fn invariante(&self, n: usize) -> bool {
        n < 2 || self.largo(n - 2) > self.largo(n - 1) + self.largo(n)
    }

    /// `MergeCollapse`: fusiona tramos vecinos hasta restablecer los invariantes de la pila.
    fn fusionar_hasta_invariante(&mut self) {
        while self.tramos.len() > 1 {
            let mut n = self.tramos.len() - 2;
            if !self.invariante(n + 1) || !self.invariante(n) {
                // Un invariante solo puede fallar con n >= 1, así que `n - 1` existe.
                if let Some(m) = n.checked_sub(1) {
                    if self.largo(m) < self.largo(n + 1) {
                        n = m;
                    }
                }
                self.fusionar_en(n);
            } else if self.largo(n) <= self.largo(n + 1) {
                self.fusionar_en(n);
            } else {
                break;
            }
        }
    }

    /// `MergeForceCollapse`: al final, fusiona toda la pila.
    fn fusionar_todo(&mut self) {
        while self.tramos.len() > 1 {
            let mut n = self.tramos.len() - 2;
            if n > 0 && self.largo(n - 1) < self.largo(n + 1) {
                n -= 1;
            }
            self.fusionar_en(n);
        }
    }

    /// `MergeAt`: fusiona los tramos `i` e `i + 1` de la pila.
    fn fusionar_en(&mut self, i: usize) {
        let (mut base_a, mut largo_a) = self.tramos[i];
        let (base_b, largo_b) = self.tramos[i + 1];
        self.tramos[i].1 = largo_a + largo_b;
        self.tramos.remove(i + 1);
        // Lo que de A va antes que el primero de B ya está en su sitio.
        let k = galope_derecha(
            &mut self.cmp,
            &self.trabajo,
            self.trabajo[base_b],
            base_a,
            largo_a,
            0,
        );
        base_a += k;
        largo_a -= k;
        if largo_a == 0 {
            return;
        }
        // Y lo que de B va detrás del último de A, también.
        let largo_b = galope_izquierda(
            &mut self.cmp,
            &self.trabajo,
            self.trabajo[base_a + largo_a - 1],
            base_b,
            largo_b,
            largo_b - 1,
        );
        if largo_b == 0 {
            return;
        }
        if largo_a <= largo_b {
            self.fusion_baja(base_a, largo_a, base_b, largo_b);
        } else {
            self.fusion_alta(base_a, largo_a, base_b, largo_b);
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn estable_y_descendente() {
        let mut v: Vec<(i32, char)> = vec![(2, 'a'), (1, 'b'), (2, 'c'), (1, 'd'), (3, 'e')];
        ordenar_js(&mut v, |a, b| f64::from(b.0 - a.0));
        assert_eq!(v, vec![(3, 'e'), (2, 'a'), (2, 'c'), (1, 'b'), (1, 'd')]);
    }

    #[test]
    fn listas_vacias_y_de_uno() {
        let mut v: Vec<f64> = Vec::new();
        ordenar_js(&mut v, |a, b| a - b);
        assert!(v.is_empty());
        let mut v = vec![f64::NAN];
        ordenar_js(&mut v, |a, b| a - b);
        assert_eq!(v.len(), 1);
    }

    #[test]
    fn grandes_con_galope_ordenan() {
        // Bloques ordenados encadenados: fuerzan tramos largos, fusiones y galope.
        let v: Vec<i64> = (0..5000).map(|i| (i % 700) * 3 + (i / 700)).collect();
        let mut o = v.clone();
        ordenar_js(&mut o, |a, b| (*a - *b) as f64);
        let mut esperado = v;
        esperado.sort();
        assert_eq!(o, esperado);
    }
}
