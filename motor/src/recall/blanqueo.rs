//! Blanqueo «all-but-the-top» del recall (porte de `src/whiten.js`): descomprime la anisotropía
//! del embebedor restando a cada vector lo que comparten todos (la media del corpus y sus `k`
//! componentes principales) y renormalizando. La similitud en ese espacio separa más que el coseno
//! crudo. Es una palanca opcional del recall (`whiten`).
//!
//! Dueño: el recall, no el embebedor. La transformación se calcula con los vectores del CORPUS
//! (dato del almacén, que se los da al recall con `recuperacion::vectores_de_activas`) y solo sirve
//! para puntuar candidatos; el embebedor no sabe nada del corpus.
//!
//! Paridad al bit con Node: los vectores de Node son `Float32Array`, así que cada escritura se
//! redondea a `f32` tras operar en `f64` (aquí, `(f64 op f64) as f32`, sin fusionar productos y
//! sumas); los productos escalares suman en `f64` de 0 a `n - 1`. El arranque de cada componente
//! es `Math.sin(i + 1 + c)` guardado en `f32`: [`sin_f32`] da el `f32` correctamente redondeado, que
//! es lo que queda del `Math.sin` de V8 al guardarlo (comprobado sobre los 1.032 valores que se
//! usan). Los vectores del corpus son los `f32` exactos del almacén, no el texto de `vec_to_json`
//! que relee Node (DA-2).
//!
//! Puerta pública: [`Blanqueo`], [`producto_escalar`], [`resolver_componentes`],
//! [`COMPONENTES_PREDETERMINADAS`] e [`ITERACIONES`].

use crate::config::Config;
use crate::inferencia::matematicas::sin_f32;

/// Iteraciones de potencia por componente.
pub const ITERACIONES: usize = 30;
/// Componentes que se quitan sin opción ni entorno (`ENGRAM_WHITEN_K`).
pub const COMPONENTES_PREDETERMINADAS: usize = 2;
/// Por debajo de esta norma un vector no se normaliza (se deja como está).
const NORMA_MINIMA: f64 = 1e-12;

/// Media y componentes principales del corpus.
#[derive(Debug, Clone, PartialEq)]
pub struct Blanqueo {
    media: Vec<f32>,
    componentes: Vec<Vec<f32>>,
}

/// `whitenDot`: `Σ a[i] · b[i]` en `f64`, de 0 a `n - 1`.
pub fn producto_escalar(a: &[f32], b: &[f32]) -> f64 {
    a.iter()
        .zip(b)
        .fold(0.0, |s, (x, y)| s + f64::from(*x) * f64::from(*y))
}

/// `l2normalize`: divide por la norma salvo que sea casi nula.
fn normalizar(v: &mut [f32]) {
    let norma = v
        .iter()
        .fold(0.0, |s, x| s + f64::from(*x) * f64::from(*x))
        .sqrt();
    if norma < NORMA_MINIMA {
        return;
    }
    for x in v {
        *x = (f64::from(*x) / norma) as f32;
    }
}

/// `v ← v - (v·c)·c`, con cada escritura en `f32`.
fn quitar_componente(v: &mut [f32], c: &[f32]) {
    let p = producto_escalar(v, c);
    for (x, ci) in v.iter_mut().zip(c) {
        *x = (f64::from(*x) - p * f64::from(*ci)) as f32;
    }
}

/// Componentes que se quitan: la opción finita manda (`for (c = 0; c < k; c++)`: las enteras
/// desde 0 menores que `k`, con tope en la dimensión, que es cuantas direcciones hay); si no,
/// `ENGRAM_WHITEN_K` por el lector único (entero de 1 a 64 del catálogo, D-731); si falta o el
/// catálogo no lo admite, 2 (D-94; Node quitaba 0 componentes y solo centraba).
pub fn resolver_componentes(opcion: Option<f64>, config: &Config, dimension: usize) -> usize {
    match opcion.filter(|k| k.is_finite()) {
        Some(k) => (k.ceil().max(0.0) as usize).min(dimension),
        None => config
            .numero("ENGRAM_WHITEN_K")
            .map_or(COMPONENTES_PREDETERMINADAS, |n| (n as usize).min(dimension)),
    }
}

impl Blanqueo {
    /// `computeWhitening`: media del corpus y `componentes` direcciones principales del corpus
    /// centrado por iteración de potencia con deflación, arranque determinista. `vectores` van en
    /// el orden del corpus (el de ids): el orden de las sumas fija los bits.
    pub fn calcular(dimension: usize, vectores: &[Vec<f32>], componentes: usize) -> Blanqueo {
        let mut media = vec![0.0_f32; dimension];
        for v in vectores {
            for (m, x) in media.iter_mut().zip(v) {
                *m = (f64::from(*m) + f64::from(*x)) as f32;
            }
        }
        let n = vectores.len().max(1) as f64;
        for m in &mut media {
            *m = (f64::from(*m) / n) as f32;
        }
        let centrados: Vec<Vec<f32>> = vectores
            .iter()
            .map(|v| {
                v.iter()
                    .zip(&media)
                    .map(|(x, m)| (f64::from(*x) - f64::from(*m)) as f32)
                    .collect()
            })
            .collect();
        let mut halladas: Vec<Vec<f32>> = Vec::with_capacity(componentes);
        for c in 0..componentes {
            let mut v: Vec<f32> = (0..dimension)
                .map(|i| sin_f32((i + 1 + c) as f32))
                .collect();
            normalizar(&mut v);
            for _ in 0..ITERACIONES {
                // w = Σ_x x · (x·v): la covarianza aplicada sin formarla.
                let mut w = vec![0.0_f32; dimension];
                for x in &centrados {
                    let proyeccion = producto_escalar(x, &v);
                    for (wi, xi) in w.iter_mut().zip(x) {
                        *wi = (f64::from(*wi) + proyeccion * f64::from(*xi)) as f32;
                    }
                }
                for pc in &halladas {
                    quitar_componente(&mut w, pc);
                }
                normalizar(&mut w);
                v = w;
            }
            halladas.push(v);
        }
        Blanqueo {
            media,
            componentes: halladas,
        }
    }

    /// `applyWhiten`: centra, quita las componentes y normaliza.
    pub fn aplicar(&self, vector: &[f32]) -> Vec<f32> {
        let mut v: Vec<f32> = vector
            .iter()
            .zip(&self.media)
            .map(|(x, m)| (f64::from(*x) - f64::from(*m)) as f32)
            .collect();
        for pc in &self.componentes {
            quitar_componente(&mut v, pc);
        }
        normalizar(&mut v);
        v
    }

    /// Media del corpus.
    pub fn media(&self) -> &[f32] {
        &self.media
    }

    /// Componentes principales quitadas, en el orden en que se hallaron.
    pub fn componentes(&self) -> &[Vec<f32>] {
        &self.componentes
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn sin_componentes_solo_centra_y_normaliza() {
        let b = Blanqueo::calcular(2, &[vec![1.0, 0.0], vec![3.0, 0.0]], 0);
        assert_eq!(b.media(), &[2.0, 0.0]);
        assert_eq!(b.aplicar(&[2.0, 5.0]), vec![0.0, 1.0]);
        // Un vector igual a la media no se normaliza (norma nula).
        assert_eq!(b.aplicar(&[2.0, 0.0]), vec![0.0, 0.0]);
    }

    #[test]
    fn la_componente_dominante_se_quita() {
        let corpus = vec![
            vec![2.0, 0.1],
            vec![-2.0, -0.1],
            vec![1.0, 0.0],
            vec![-1.0, 0.0],
        ];
        let b = Blanqueo::calcular(2, &corpus, 1);
        let blanco = b.aplicar(&[1.0, 1.0]);
        assert!(blanco[0].abs() < 0.1 && blanco[1].abs() > 0.99);
    }

    #[test]
    fn componentes_por_opcion_entorno_y_defecto() {
        let vacia = Config::desde_pares([("X", "1")]);
        assert_eq!(resolver_componentes(Some(1.5), &vacia, 1024), 2);
        assert_eq!(resolver_componentes(Some(-1.0), &vacia, 1024), 0);
        assert_eq!(resolver_componentes(Some(1e300), &vacia, 1024), 1024);
        assert_eq!(resolver_componentes(None, &vacia, 1024), 2);
        let con = |v: &str| Config::desde_pares([("ENGRAM_WHITEN_K", v)]);
        assert_eq!(resolver_componentes(None, &con("3"), 1024), 3);
        // D-731: `"3x"` ya no vale 3 (catálogo: entero de 1 a 64).
        assert_eq!(resolver_componentes(None, &con("3x"), 1024), 2);
        assert_eq!(resolver_componentes(None, &con("65"), 1024), 2);
        assert_eq!(resolver_componentes(None, &con("0"), 1024), 2);
        assert_eq!(resolver_componentes(None, &con("abc"), 1024), 2);
        assert_eq!(resolver_componentes(Some(f64::NAN), &con("4"), 1024), 4);
    }
}
