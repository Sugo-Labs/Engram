//! Árbol cuaternario de Barnes-Hut: la repulsión de todos contra todos en orden n·log n.
//!
//! Se reconstruye en cada paso a partir de las posiciones. Los cuerpos se ordenan por su código de
//! Morton (posición cuantizada a 16 bits por eje y bits intercalados), así que cada celda es un
//! tramo contiguo de esa lista y el árbol sale de partir tramos, sin punteros ni inserciones. El
//! orden de la lista y el de recorrido son fijos: el resultado es el mismo bit a bit en cada
//! ejecución.

/// Niveles de subdivisión: los que caben en el código de Morton de 32 bits (16 por eje).
const NIVELES: u32 = 16;

/// Cuerpos por debajo de los cuales una celda ya no se parte (sus interacciones se suman una a
/// una). Una hoja algo gruesa recorre menos celdas y cuesta lo mismo en exactitud.
const HOJA: usize = 8;

/// Marca de «sin hijo» en un cuadrante.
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
    cx: f64,
    cy: f64,
    /// Suma de las masas de sus cuerpos.
    masa: f64,
    /// Cuadrado del lado de la celda (el criterio de apertura compara cuadrados: sin raíz).
    lado2: f64,
    inicio: usize,
    fin: usize,
    hoja: bool,
    hijos: [usize; 4],
}

/// El árbol y sus búferes, reutilizados de un paso al siguiente para no reservar memoria en cada
/// uno.
#[derive(Debug, Default)]
pub(super) struct Arbol {
    celdas: Vec<Celda>,
    /// `(código de Morton, cuerpo)`, ordenado: cada celda es un tramo contiguo.
    claves: Vec<(u32, usize)>,
    /// Posición de cada cuerpo en `claves`: dice en O(1) si un cuerpo está dentro de una celda.
    rango: Vec<usize>,
    /// Pila del recorrido.
    pila: Vec<usize>,
}

/// Separa los bits de un valor de 16 bits para intercalarlos con los de otro (código de Morton).
fn espaciar(v: u32) -> u32 {
    let mut x = v & 0xFFFF;
    x = (x | (x << 8)) & 0x00FF_00FF;
    x = (x | (x << 4)) & 0x0F0F_0F0F;
    x = (x | (x << 2)) & 0x3333_3333;
    (x | (x << 1)) & 0x5555_5555
}

impl Arbol {
    /// Reconstruye el árbol para las posiciones `xs`, `ys` y las masas `masa` (mismas longitudes).
    pub(super) fn construir(&mut self, xs: &[f64], ys: &[f64], masa: &[f64]) {
        self.celdas.clear();
        self.claves.clear();
        let n = xs.len();
        if n == 0 {
            return;
        }
        let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
        let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for (&x, &y) in xs.iter().zip(ys) {
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        let lado = (max_x - min_x).max(max_y - min_y);
        // Todos en el mismo punto (o uno solo): lado 0 y todos al código 0, una sola hoja.
        let factor = if lado > 0.0 { 65_536.0 / lado } else { 0.0 };
        for (cuerpo, (&x, &y)) in xs.iter().zip(ys).enumerate() {
            // `as` satura (y lleva NaN a 0): el borde superior cae en la última casilla.
            let qx = (((x - min_x) * factor) as u32).min(0xFFFF);
            let qy = (((y - min_y) * factor) as u32).min(0xFFFF);
            self.claves
                .push((espaciar(qx) | (espaciar(qy) << 1), cuerpo));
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
        self.partir(0, n, 0, lado, xs, ys, masa);
    }

    /// Crea la celda del tramo `[inicio, fin)` en el nivel `nivel` (lado `lado`) y, si no es hoja,
    /// sus hijos. Devuelve su índice. La recursión tiene como mucho [`NIVELES`] + 1 niveles.
    #[expect(
        clippy::too_many_arguments,
        reason = "recursión privada: agrupar los argumentos en un struct solo añadiría un salto"
    )]
    fn partir(
        &mut self,
        inicio: usize,
        fin: usize,
        nivel: u32,
        lado: f64,
        xs: &[f64],
        ys: &[f64],
        masa: &[f64],
    ) -> usize {
        let indice = self.celdas.len();
        let mut celda = Celda {
            cx: 0.0,
            cy: 0.0,
            masa: 0.0,
            lado2: lado * lado,
            inicio,
            fin,
            hoja: fin - inicio <= HOJA || nivel >= NIVELES,
            hijos: [NINGUNO; 4],
        };
        self.celdas.push(celda);
        let (mut m, mut sx, mut sy) = (0.0, 0.0, 0.0);
        if celda.hoja {
            for &(_, cuerpo) in self.claves.get(inicio..fin).unwrap_or(&[]) {
                if let (Some(&mc), Some(&x), Some(&y)) =
                    (masa.get(cuerpo), xs.get(cuerpo), ys.get(cuerpo))
                {
                    m += mc;
                    sx += mc * x;
                    sy += mc * y;
                }
            }
        } else {
            // Los dos bits de este nivel en el código: los hijos son tramos consecutivos porque
            // la lista está ordenada y todos los del tramo comparten los bits de niveles previos.
            let desplazamiento = 2 * (NIVELES - 1 - nivel);
            let mut a = inicio;
            for (cuadrante, hijo) in (0u32..4).zip(celda.hijos.iter_mut()) {
                let b = a + self.claves.get(a..fin).map_or(0, |tramo| {
                    tramo
                        .partition_point(|&(codigo, _)| (codigo >> desplazamiento) & 3 <= cuadrante)
                });
                if b > a {
                    let h = self.partir(a, b, nivel + 1, lado / 2.0, xs, ys, masa);
                    if let Some(c) = self.celdas.get(h) {
                        m += c.masa;
                        sx += c.masa * c.cx;
                        sy += c.masa * c.cy;
                    }
                    *hijo = h;
                }
                a = b;
            }
        }
        // Las masas son >= 1, así que una celda con cuerpos nunca tiene masa 0.
        if m > 0.0 {
            celda.cx = sx / m;
            celda.cy = sy / m;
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
        xs: &[f64],
        ys: &[f64],
        masa: &[f64],
        apertura2: f64,
    ) -> (f64, f64) {
        let (Some(&ri), Some(&xi), Some(&yi)) = (self.rango.get(i), xs.get(i), ys.get(i)) else {
            return (0.0, 0.0);
        };
        let (mut fx, mut fy) = (0.0, 0.0);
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
            let (dx, dy) = (xi - celda.cx, yi - celda.cy);
            let d2 = dx * dx + dy * dy;
            if !dentro && celda.lado2 < apertura2 * d2 {
                let f = celda.masa / d2.max(D2_MINIMO);
                fx += dx * f;
                fy += dy * f;
            } else if celda.hoja {
                for &(_, j) in self.claves.get(celda.inicio..celda.fin).unwrap_or(&[]) {
                    if j == i {
                        continue;
                    }
                    let (Some(&xj), Some(&yj), Some(&mj)) = (xs.get(j), ys.get(j), masa.get(j))
                    else {
                        continue;
                    };
                    let (mut dx, mut dy) = (xi - xj, yi - yj);
                    let mut d2 = dx * dx + dy * dy;
                    if d2 == 0.0 {
                        // Dos cuerpos en el mismo punto no tienen dirección que los separe: se
                        // empujan por el eje x en sentidos opuestos según su orden, o seguirían
                        // juntos para siempre si reciben las mismas fuerzas del resto.
                        dx = if i > j {
                            SEPARACION_MINIMA
                        } else {
                            -SEPARACION_MINIMA
                        };
                        dy = 0.0;
                    }
                    d2 = d2.max(D2_MINIMO);
                    let f = mj / d2;
                    fx += dx * f;
                    fy += dy * f;
                }
            } else {
                self.pila
                    .extend(celda.hijos.iter().copied().filter(|&h| h != NINGUNO));
            }
        }
        (fx, fy)
    }
}
