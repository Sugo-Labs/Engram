//! Referencia del orden de la GPU (§9.1.4), SOLO para pruebas: la cuenta del producto Q8_0 del
//! núcleo escrita en Rust corriente, para comparar bit a bit su salida.
//!
//! Por qué existe y por qué vale como árbitro: el entero de cada bloque es exacto (|e| < 2^24 cabe
//! en f32) y `f32::mul_add` es un `fma` con un solo redondeo en cualquier procesador, igual que
//! `fma.rn.f32` en la gráfica. Con el mismo orden de bloques y la misma escala `sx * sw`, la
//! referencia y el núcleo han de dar los mismos bits; si no, uno de los dos se equivoca. El
//! procesador de producción (8 carriles de AVX2) suma en otro orden y solo coincide con
//! tolerancia, de modo que NO sirve de árbitro bit a bit. También la usa la red de referencia de
//! la vía GPU del reranker (`reranker/red/pruebas_gpu.rs`).

/// Operandos del producto en la disposición del núcleo: `act` `[M][K]`, `esc_act` `[K/32][M]`,
/// `pesos` `[N][K]`, `esc_pesos` `[K/32][N]`, `sesgo` `[N]`.
pub(crate) struct Operandos<'a> {
    pub act: &'a [i8],
    pub esc_act: &'a [f32],
    pub pesos: &'a [i8],
    pub esc_pesos: &'a [f32],
    pub sesgo: &'a [f32],
    pub m: usize,
    pub n: usize,
    pub k: usize,
}

impl Operandos<'_> {
    /// Salida `(fila, col)`: `acc = 0`; por cada bloque `b` en orden creciente, `acc = fma(sx *
    /// sw, e_b, acc)` con `e_b` la suma entera exacta de los 32 productos; al final `acc + sesgo`.
    pub(crate) fn elemento(&self, fila: usize, col: usize) -> f32 {
        let k = self.k;
        let mut acc = 0f32;
        for b in 0..k / 32 {
            let a = &self.act[fila * k + b * 32..][..32];
            let w = &self.pesos[col * k + b * 32..][..32];
            let e: i32 = a
                .iter()
                .zip(w)
                .map(|(&x, &y)| i32::from(x) * i32::from(y))
                .sum();
            let escala = self.esc_act[b * self.m + fila] * self.esc_pesos[b * self.n + col];
            acc = escala.mul_add(e as f32, acc);
        }
        acc + self.sesgo[col]
    }

    /// La misma cuenta con el orden y el redondeo en f64, sin `fma`: cota de lo que se aleja
    /// cualquier orden de suma en f32. Devuelve también la suma de módulos, que mide la escala
    /// del error posible.
    pub(super) fn elemento_f64(&self, fila: usize, col: usize) -> (f64, f64) {
        let k = self.k;
        let (mut suma, mut modulos) =
            (f64::from(self.sesgo[col]), f64::from(self.sesgo[col]).abs());
        for b in 0..k / 32 {
            let a = &self.act[fila * k + b * 32..][..32];
            let w = &self.pesos[col * k + b * 32..][..32];
            let e: i32 = a
                .iter()
                .zip(w)
                .map(|(&x, &y)| i32::from(x) * i32::from(y))
                .sum();
            let escala = f64::from(self.esc_act[b * self.m + fila])
                * f64::from(self.esc_pesos[b * self.n + col]);
            suma += escala * f64::from(e);
            modulos += (escala * f64::from(e)).abs();
        }
        (suma, modulos)
    }

    /// Todas las salidas `[M][N]`.
    pub(super) fn todo(&self) -> Vec<f32> {
        (0..self.m)
            .flat_map(|f| (0..self.n).map(move |c| (f, c)))
            .map(|(f, c)| self.elemento(f, c))
            .collect()
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::inferencia::gpu::pruebas::{real, siguiente};

    fn al_azar(m: usize, n: usize, k: usize, semilla: u32) -> [Vec<f32>; 3] {
        let mut s = semilla;
        [
            (0..(k / 32) * m).map(|_| real(&mut s, 0.03)).collect(),
            (0..(k / 32) * n).map(|_| real(&mut s, 0.01)).collect(),
            (0..n).map(|_| real(&mut s, 2.0)).collect(),
        ]
    }

    #[test]
    fn la_referencia_coincide_con_f64_dentro_de_la_cota_de_redondeo() {
        let (m, n, k) = (6, 9, 1024);
        let mut s = 7u32;
        let act: Vec<i8> = (0..m * k)
            .map(|_| (siguiente(&mut s) >> 24) as u8 as i8)
            .collect();
        let pesos: Vec<i8> = (0..n * k)
            .map(|_| (siguiente(&mut s) >> 24) as u8 as i8)
            .collect();
        let [esc_act, esc_pesos, sesgo] = al_azar(m, n, k, 99);
        let o = Operandos {
            act: &act,
            esc_act: &esc_act,
            pesos: &pesos,
            esc_pesos: &esc_pesos,
            sesgo: &sesgo,
            m,
            n,
            k,
        };
        for f in 0..m {
            for c in 0..n {
                let (exacto, modulos) = o.elemento_f64(f, c);
                let y = f64::from(o.elemento(f, c));
                // 32 bloques, un redondeo f32 (2^-24) por escala, fma y suma: 8 * 2^-24 de la
                // suma de módulos sobra con holgura y sigue siendo un límite estrecho.
                assert!(
                    (y - exacto).abs() <= 8.0 * 2f64.powi(-24) * modulos,
                    "({f}, {c}): {y:e} frente a {exacto:e}"
                );
            }
        }
        assert_eq!(o.todo().len(), m * n);
    }

    #[test]
    fn con_un_solo_bloque_es_el_producto_redondeado_una_vez() {
        // K = 32: `fma(s, e, 0)` es `s * e` redondeado una vez, más el sesgo.
        let act = vec![3i8; 32];
        let pesos = vec![-5i8; 32];
        let o = Operandos {
            act: &act,
            esc_act: &[0.125],
            pesos: &pesos,
            esc_pesos: &[0.0625],
            sesgo: &[0.5],
            m: 1,
            n: 1,
            k: 32,
        };
        assert_eq!(o.elemento(0, 0), 0.125 * 0.0625 * (-480.0) + 0.5);
    }
}
