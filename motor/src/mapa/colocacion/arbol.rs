//! Árbol octal de Barnes-Hut: la repulsión de todos contra todos en orden n·log n.
//!
//! Se reconstruye en cada paso a partir de las posiciones. Los cuerpos se ordenan por su código de
//! Morton (posición cuantizada a [`NIVELES`] bits por eje y bits intercalados), así que cada celda
//! es un tramo contiguo de esa lista y el árbol sale de partir tramos, sin punteros ni
//! inserciones. El orden de la lista y el de recorrido son fijos: el resultado es el mismo bit a
//! bit en cada ejecución.

use super::Punto;

/// Niveles de subdivisión: los que caben en un código de Morton de 64 bits (21 por eje).
const NIVELES: u32 = 21;

/// Casillas por eje en el nivel más fino (2 elevado a [`NIVELES`]).
const CASILLAS: f64 = (1u64 << NIVELES) as f64;

/// Mayor casilla de un eje.
const ULTIMA: u64 = (1u64 << NIVELES) - 1;

/// Cuerpos por debajo de los cuales una celda ya no se parte (sus interacciones se suman una a
/// una). Una hoja algo gruesa recorre menos celdas y cuesta lo mismo en exactitud.
const HOJA: usize = 8;

/// Marca de «sin hijo» en un octante.
const NINGUNO: usize = usize::MAX;

/// Distancia mínima con la que se calcula una repulsión: por debajo, la fuerza (inversa a la
/// distancia) se dispararía sin aportar nada que el tope de desplazamiento no vaya a recortar.
const SEPARACION_MINIMA: f64 = 1e-2;

/// Cuadrado de [`SEPARACION_MINIMA`].
const D2_MINIMO: f64 = SEPARACION_MINIMA * SEPARACION_MINIMA;

/// Una celda del árbol: el tramo `[inicio, fin)` de la lista ordenada y su masa agregada.
#[derive(Debug, Clone, Copy)]
struct Celda {
    /// Centro de masas.
    centro: Punto,
    /// Suma de las masas de sus cuerpos.
    masa: f64,
    /// Cuadrado del lado de la celda (el criterio de apertura compara cuadrados: sin raíz).
    lado2: f64,
    inicio: usize,
    fin: usize,
    hoja: bool,
    hijos: [usize; 8],
}

/// El árbol y sus búferes, reutilizados de un paso al siguiente para no reservar memoria en cada
/// uno.
#[derive(Debug, Default)]
pub(super) struct Arbol {
    celdas: Vec<Celda>,
    /// `(código de Morton, cuerpo)`, ordenado: cada celda es un tramo contiguo.
    claves: Vec<(u64, usize)>,
    /// Posición de cada cuerpo en `claves`: dice en O(1) si un cuerpo está dentro de una celda.
    rango: Vec<usize>,
    /// Pila del recorrido.
    pila: Vec<usize>,
}

/// Separa los bits de un valor de 21 bits dejando dos ceros entre cada dos, para intercalarlo con
/// los de los otros dos ejes (código de Morton en 3D).
fn espaciar(v: u64) -> u64 {
    let mut x = v & 0x1F_FFFF;
    x = (x | (x << 32)) & 0x001F_0000_0000_FFFF;
    x = (x | (x << 16)) & 0x001F_0000_FF00_00FF;
    x = (x | (x << 8)) & 0x100F_00F0_0F00_F00F;
    x = (x | (x << 4)) & 0x10C3_0C30_C30C_30C3;
    (x | (x << 2)) & 0x1249_2492_4924_9249
}

/// Casilla de una coordenada en `[0, ULTIMA]`. `as` satura (y lleva `NaN` a 0): el borde superior
/// cae en la última casilla.
fn casilla(v: f64, minimo: f64, factor: f64) -> u64 {
    (((v - minimo) * factor) as u64).min(ULTIMA)
}

impl Arbol {
    /// Reconstruye el árbol para las posiciones `pos` y las masas `masa` (mismas longitudes).
    pub(super) fn construir(&mut self, pos: &[Punto], masa: &[f64]) {
        self.celdas.clear();
        self.claves.clear();
        let n = pos.len();
        if n == 0 {
            return;
        }
        let mut min = Punto::nuevo(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut max = Punto::nuevo(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in pos {
            min = Punto::nuevo(min.x.min(p.x), min.y.min(p.y), min.z.min(p.z));
            max = Punto::nuevo(max.x.max(p.x), max.y.max(p.y), max.z.max(p.z));
        }
        let lado = (max.x - min.x).max(max.y - min.y).max(max.z - min.z);
        // Todos en el mismo punto (o uno solo): lado 0 y todos al código 0, una sola hoja.
        let factor = if lado > 0.0 { CASILLAS / lado } else { 0.0 };
        for (cuerpo, p) in pos.iter().enumerate() {
            let codigo = espaciar(casilla(p.x, min.x, factor))
                | (espaciar(casilla(p.y, min.y, factor)) << 1)
                | (espaciar(casilla(p.z, min.z, factor)) << 2);
            self.claves.push((codigo, cuerpo));
        }
        // Las claves son únicas (llevan el cuerpo): el orden no depende del algoritmo de orden.
        self.claves.sort_unstable();
        self.rango.clear();
        self.rango.resize(n, 0);
        for (posicion, &(_, cuerpo)) in self.claves.iter().enumerate() {
            if let Some(r) = self.rango.get_mut(cuerpo) {
                *r = posicion;
            }
        }
        self.partir(0, n, 0, lado, pos, masa);
    }

    /// Crea la celda del tramo `[inicio, fin)` en el nivel `nivel` (lado `lado`) y, si no es hoja,
    /// sus hijos. Devuelve su índice. La recursión tiene como mucho [`NIVELES`] + 1 niveles.
    fn partir(
        &mut self,
        inicio: usize,
        fin: usize,
        nivel: u32,
        lado: f64,
        pos: &[Punto],
        masa: &[f64],
    ) -> usize {
        let indice = self.celdas.len();
        let mut celda = Celda {
            centro: Punto::ORIGEN,
            masa: 0.0,
            lado2: lado * lado,
            inicio,
            fin,
            hoja: fin - inicio <= HOJA || nivel >= NIVELES,
            hijos: [NINGUNO; 8],
        };
        self.celdas.push(celda);
        let (mut m, mut suma) = (0.0, Punto::ORIGEN);
        if celda.hoja {
            for &(_, cuerpo) in self.claves.get(inicio..fin).unwrap_or(&[]) {
                if let (Some(&mc), Some(&p)) = (masa.get(cuerpo), pos.get(cuerpo)) {
                    m += mc;
                    suma += p * mc;
                }
            }
        } else {
            // Los tres bits de este nivel en el código: los hijos son tramos consecutivos porque
            // la lista está ordenada y todos los del tramo comparten los bits de niveles previos.
            let desplazamiento = 3 * (NIVELES - 1 - nivel);
            let mut a = inicio;
            for (octante, hijo) in (0u64..8).zip(celda.hijos.iter_mut()) {
                let b = a + self.claves.get(a..fin).map_or(0, |tramo| {
                    tramo.partition_point(|&(codigo, _)| (codigo >> desplazamiento) & 7 <= octante)
                });
                if b > a {
                    let h = self.partir(a, b, nivel + 1, lado / 2.0, pos, masa);
                    if let Some(c) = self.celdas.get(h) {
                        m += c.masa;
                        suma += c.centro * c.masa;
                    }
                    *hijo = h;
                }
                a = b;
            }
        }
        // Las masas son >= 1, así que una celda con cuerpos nunca tiene masa 0.
        if m > 0.0 {
            celda.centro = suma / m;
        }
        celda.masa = m;
        if let Some(c) = self.celdas.get_mut(indice) {
            *c = celda;
        }
        indice
    }

    /// Repulsión que recibe el cuerpo `i` de todos los demás: `Σ m_j · (p_i - p_j) / d²`, sin la
    /// constante ni la masa de `i` (las pone quien llama). Una celda se toma como un solo cuerpo
    /// en su centro de masas si no contiene a `i` y su lado al cuadrado es menor que `apertura2`
    /// por la distancia al cuadrado.
    pub(super) fn repulsion(
        &mut self,
        i: usize,
        pos: &[Punto],
        masa: &[f64],
        apertura2: f64,
    ) -> Punto {
        let (Some(&ri), Some(&pi)) = (self.rango.get(i), pos.get(i)) else {
            return Punto::ORIGEN;
        };
        let mut f = Punto::ORIGEN;
        self.pila.clear();
        if !self.celdas.is_empty() {
            self.pila.push(0);
        }
        // Cada celda entra en la pila como mucho una vez: el lazo termina en tantas vueltas como
        // celdas haya.
        while let Some(c) = self.pila.pop() {
            let Some(celda) = self.celdas.get(c) else {
                continue;
            };
            let dentro = (celda.inicio..celda.fin).contains(&ri);
            let d = pi - celda.centro;
            let d2 = d.norma2();
            if !dentro && celda.lado2 < apertura2 * d2 {
                f += d * (celda.masa / d2.max(D2_MINIMO));
            } else if celda.hoja {
                for &(_, j) in self.claves.get(celda.inicio..celda.fin).unwrap_or(&[]) {
                    if j == i {
                        continue;
                    }
                    let (Some(&pj), Some(&mj)) = (pos.get(j), masa.get(j)) else {
                        continue;
                    };
                    let mut d = pi - pj;
                    let mut d2 = d.norma2();
                    if d2 == 0.0 {
                        // Dos cuerpos en el mismo punto no tienen dirección que los separe: se
                        // empujan por el eje x en sentidos opuestos según su orden, o seguirían
                        // juntos para siempre si reciben las mismas fuerzas del resto.
                        let x = if i > j {
                            SEPARACION_MINIMA
                        } else {
                            -SEPARACION_MINIMA
                        };
                        d = Punto::nuevo(x, 0.0, 0.0);
                    }
                    d2 = d2.max(D2_MINIMO);
                    f += d * (mj / d2);
                }
            } else {
                self.pila
                    .extend(celda.hijos.iter().copied().filter(|&h| h != NINGUNO));
            }
        }
        f
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::azar::Azar;

    #[test]
    fn el_codigo_de_morton_intercala_los_tres_ejes() {
        assert_eq!(espaciar(0), 0);
        assert_eq!(espaciar(1), 1);
        assert_eq!(espaciar(0b11), 0b1001);
        assert_eq!(espaciar(0b101), 0b1_000_001);
        assert_eq!(espaciar(ULTIMA), 0x1249_2492_4924_9249);
        // Lo que pasa de 21 bits no se cuela en el código.
        assert_eq!(espaciar(1 << 21), 0);
    }

    /// Repulsión exacta, todos contra todos, para comparar con el árbol.
    fn exacta(i: usize, pos: &[Punto], masa: &[f64]) -> Punto {
        let mut f = Punto::ORIGEN;
        for (j, (&pj, &mj)) in pos.iter().zip(masa).enumerate() {
            if j != i {
                let d = pos[i] - pj;
                f += d * (mj / d.norma2().max(D2_MINIMO));
            }
        }
        f
    }

    #[test]
    fn la_repulsion_del_arbol_se_parece_a_la_exacta_y_con_apertura_cero_es_exacta() {
        let mut azar = Azar::nuevo(5);
        let pos: Vec<Punto> = (0..600)
            .map(|_| Punto::nuevo(100.0 * azar.real(), 100.0 * azar.real(), 20.0 * azar.real()))
            .collect();
        let masa: Vec<f64> = (0..600).map(|k| 1.0 + (k % 7) as f64).collect();
        let mut arbol = Arbol::default();
        arbol.construir(&pos, &masa);
        let (mut error, mut total) = (0.0, 0.0);
        for i in 0..pos.len() {
            let e = exacta(i, &pos, &masa);
            let cero = arbol.repulsion(i, &pos, &masa, 0.0);
            assert!(cero.distancia(e) <= 1e-9 * e.norma().max(1.0), "nodo {i}");
            let apertura = super::super::Ajustes::default().apertura;
            let aprox = arbol.repulsion(i, &pos, &masa, apertura * apertura);
            error += aprox.distancia(e);
            total += e.norma();
        }
        // Error relativo medio de la aproximación con la apertura de fábrica.
        eprintln!("árbol: error relativo medio {:.4}", error / total);
        assert!(error / total < 0.05, "error relativo {}", error / total);
    }
}
