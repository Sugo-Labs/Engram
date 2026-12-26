//! Almacén en bloques de 8 vectores intercalados y distancia coseno EXACTA de sqlite-vec.
//!
//! Por qué bloques de 8 intercalados por dimensión: `datos[(bloque × dim + d) × 8 + carril]`. Cada
//! carril acumula el producto escalar de SU vector en el orden secuencial de siempre
//! (`d = 0, 1, 2...`), pero los 8 carriles se avanzan a la vez: el compilador los vectoriza sin
//! `unsafe` ni intrínsecos y SIN cambiar el orden de suma de ningún vector, que es lo que
//! garantiza el mismo bit que sqlite-vec (decisión 8 del dueño). Reordenar la suma (por ejemplo
//! 8 acumuladores por vector) sería más rápido pero cambiaría el último bit de algunas
//! distancias y el orden de los casi empates.
//!
//! La fórmula es `distance_cosine_float` de sqlite-vec 0.1.9 (`sqlite-vec.c`, 463-479): `dot`,
//! `aMag` (vector guardado) y `bMag` (consulta) se acumulan en `f32` en orden secuencial, y se
//! devuelve `1 - (dot / (sqrt(aMag) * sqrt(bMag)))` calculado en `double` (C promociona las
//! `f32` a `double` al llamar a `sqrt` y al dividir) y convertido a `f32` al salir. Rust no
//! fusiona multiplicación y suma, así que `acc += a * b` son dos redondeos igual que el C
//! compilado sin FMA (la referencia de paridad es x86-64, §4.3 de la especificación).
//!
//! Puerta pública (del crate): [`EspacioVec`], [`norma_cuadrada`], [`distancia_plana`],
//! [`distancia_final`] y [`CARRILES`].

use std::collections::{HashMap, HashSet};

use crate::almacen::id::IdMemoria;

/// Vectores por bloque. Ocho `f32` son 256 bits: un registro AVX2 (o dos de SSE/NEON).
pub(crate) const CARRILES: usize = 8;

/// Suma de los cuadrados de los componentes, en `f32` y en orden secuencial: la `aMag`/`bMag` de
/// sqlite-vec (mismos bits). Se precalcula una vez por vector guardado y una por consulta.
pub(crate) fn norma_cuadrada(v: &[f32]) -> f32 {
    let mut acumulada = 0.0_f32;
    for x in v {
        acumulada += x * x;
    }
    acumulada
}

/// Cierre de la distancia coseno: `1 - dot / (sqrt(aMag) * sqrt(bMag))` en `f64`, a `f32` al salir.
/// `raiz_consulta` es `sqrt(bMag)` ya calculada (una vez por consulta). `f64::sqrt` es la raíz
/// correctamente redondeada de IEEE 754, igual que la del C: no es de las prohibidas del
/// `clippy.toml`, que solo vigila las trascendentes de `f32`.
pub(crate) fn distancia_final(dot: f32, norma2_guardado: f32, raiz_consulta: f64) -> f32 {
    (1.0_f64 - (f64::from(dot) / (f64::from(norma2_guardado).sqrt() * raiz_consulta))) as f32
}

/// Distancia coseno de dos vectores sueltos con la suma secuencial de siempre. Sirve a los
/// vectores pendientes de una transacción (que aún no están en bloques) y es la REFERENCIA
/// escalar con la que las pruebas comparan el camino en bloques: ambos acumulan igual, así que
/// deben dar los mismos bits.
pub fn distancia_plana(guardado: &[f32], consulta: &[f32]) -> f32 {
    let mut dot = 0.0_f32;
    for (a, b) in guardado.iter().zip(consulta) {
        dot += a * b;
    }
    distancia_final(
        dot,
        norma_cuadrada(guardado),
        f64::from(norma_cuadrada(consulta)).sqrt(),
    )
}

/// Los vectores de un espacio (trigger o lesson) en bloques de [`CARRILES`], con su id y su norma.
#[derive(Clone)]
pub(crate) struct EspacioVec {
    dimension: usize,
    /// Posición → id de la memoria.
    ids: Vec<IdMemoria>,
    /// Id → posición. `usize`, el tipo de los índices, y no `u32` (auditoría 09/12, M4-12): los
    /// `as u32`/`as usize` de ida y vuelta truncaban en silencio por encima de 2^32 posiciones.
    posicion: HashMap<IdMemoria, usize>,
    /// Norma al cuadrado de cada vector (suma secuencial en `f32`, [`norma_cuadrada`]).
    normas2: Vec<f32>,
    /// `datos[(bloque × dimension + d) × CARRILES + carril]`. Los carriles de relleno del último
    /// bloque valen cero y nunca se leen (se descartan por `ids.len()`).
    datos: Vec<f32>,
}

impl EspacioVec {
    /// Espacio vacío para vectores de `dimension` componentes.
    pub(crate) fn nuevo(dimension: usize) -> EspacioVec {
        EspacioVec {
            dimension,
            ids: Vec::new(),
            posicion: HashMap::new(),
            normas2: Vec::new(),
            datos: Vec::new(),
        }
    }

    /// Número de vectores.
    pub(crate) fn len(&self) -> usize {
        self.ids.len()
    }

    /// ¿Hay vector para ese id?
    pub(crate) fn contiene(&self, id: IdMemoria) -> bool {
        self.posicion.contains_key(&id)
    }

    /// Bytes que ocupa la copia (datos, normas, ids y mapa), aproximado: para informes.
    pub(crate) fn bytes(&self) -> usize {
        self.datos.len() * size_of::<f32>()
            + self.normas2.len() * size_of::<f32>()
            + self.ids.len() * size_of::<IdMemoria>()
            // Entrada de HashMap<IdMemoria, usize> con su metadato: unos 24 bytes medidos en la spec
            // (la clave `i64` ya alinea a 8: pasar de `u32` a `usize` no cambia el tamaño).
            + self.posicion.len() * 24
    }

    /// Ids en orden de posición (pruebas y comparaciones).
    pub(crate) fn ids(&self) -> &[IdMemoria] {
        &self.ids
    }

    /// Alta o cambio del vector de `id`. El llamador YA ha validado (dimensión, finitos, norma)
    /// y pasa su `norma2` para no recalcularla; aquí solo se coloca.
    pub(crate) fn poner(&mut self, id: IdMemoria, vector: &[f32], norma2: f32) {
        debug_assert_eq!(vector.len(), self.dimension);
        let pos = match self.posicion.get(&id) {
            Some(p) => *p,
            None => {
                let p = self.ids.len();
                if p.is_multiple_of(CARRILES) {
                    // Bloque nuevo, a cero: los carriles aún sin dueño no deben guardar basura.
                    self.datos
                        .resize(self.datos.len() + self.dimension * CARRILES, 0.0);
                }
                self.ids.push(id);
                self.normas2.push(0.0);
                self.posicion.insert(id, p);
                p
            }
        };
        self.escribir(pos, vector);
        self.normas2[pos] = norma2;
    }

    /// Quita el vector de `id`: el último ocupa su hueco (O(dimensión), sin desplazar nada) y se
    /// actualiza el mapa. Devuelve si existía.
    pub(crate) fn quitar(&mut self, id: IdMemoria) -> bool {
        let Some(pos) = self.posicion.remove(&id) else {
            return false;
        };
        let ultima = self.ids.len() - 1;
        if pos != ultima {
            let ultimo_vector = self.copiar(ultima);
            self.escribir(pos, &ultimo_vector);
            let id_movido = self.ids[ultima];
            self.ids[pos] = id_movido;
            self.normas2[pos] = self.normas2[ultima];
            self.posicion.insert(id_movido, pos);
        }
        // El hueco de la última posición queda a cero; si era el único del bloque, el bloque sobra.
        self.escribir(ultima, &vec![0.0; self.dimension]);
        self.ids.pop();
        self.normas2.pop();
        if ultima.is_multiple_of(CARRILES) {
            self.datos
                .truncate(self.datos.len() - self.dimension * CARRILES);
        }
        true
    }

    /// El vector de `id`, copiado fuera de los bloques.
    pub(crate) fn vector(&self, id: IdMemoria) -> Option<Vec<f32>> {
        self.posicion.get(&id).map(|p| self.copiar(*p))
    }

    fn escribir(&mut self, pos: usize, vector: &[f32]) {
        let (bloque, carril) = (pos / CARRILES, pos % CARRILES);
        let base = bloque * self.dimension * CARRILES;
        for (d, x) in vector.iter().enumerate() {
            self.datos[base + d * CARRILES + carril] = *x;
        }
    }

    fn copiar(&self, pos: usize) -> Vec<f32> {
        let (bloque, carril) = (pos / CARRILES, pos % CARRILES);
        let base = bloque * self.dimension * CARRILES;
        (0..self.dimension)
            .map(|d| self.datos[base + d * CARRILES + carril])
            .collect()
    }

    /// Productos escalares de los 8 vectores de un bloque con la consulta. Cada carril suma en
    /// el orden `d = 0, 1, ...` (ver la cabecera del módulo).
    fn productos_punto(&self, bloque: usize, consulta: &[f32]) -> [f32; CARRILES] {
        let tamano = self.dimension * CARRILES;
        let (filas, _) = self.datos[bloque * tamano..(bloque + 1) * tamano].as_chunks::<CARRILES>();
        let mut acumulado = [0.0_f32; CARRILES];
        for (fila, q) in filas.iter().zip(consulta) {
            for (a, x) in acumulado.iter_mut().zip(fila) {
                *a += x * q;
            }
        }
        acumulado
    }

    /// Ofrece a `recoger` la distancia de cada vector que cumpla el filtro: no está en `ocultos`
    /// (ids que una transacción abierta ha cambiado o dado de baja y cuya versión vigente ya
    /// ofrece ella) y, si hay `admitidos`, está en él. Con `admitidos` se salta el cálculo de
    /// los bloques en los que no entra ninguno (filtrar ANTES de buscar, decisión 7).
    pub(crate) fn recorrer(
        &self,
        consulta: &[f32],
        raiz_consulta: f64,
        admitidos: Option<&HashSet<IdMemoria>>,
        ocultos: &HashSet<IdMemoria>,
        mut recoger: impl FnMut(IdMemoria, f32),
    ) {
        let n = self.ids.len();
        let filtrando = admitidos.is_some() || !ocultos.is_empty();
        let pasa =
            |id: &IdMemoria| !ocultos.contains(id) && admitidos.is_none_or(|a| a.contains(id));
        for bloque in 0..n.div_ceil(CARRILES) {
            let inicio = bloque * CARRILES;
            let fin = (inicio + CARRILES).min(n);
            if filtrando && !self.ids[inicio..fin].iter().any(pasa) {
                continue;
            }
            let dots = self.productos_punto(bloque, consulta);
            let ids = &self.ids[inicio..fin];
            let normas2 = &self.normas2[inicio..fin];
            for ((id, norma2), dot) in ids.iter().zip(normas2).zip(dots) {
                if filtrando && !pasa(id) {
                    continue;
                }
                recoger(*id, distancia_final(dot, *norma2, raiz_consulta));
            }
        }
    }
}
