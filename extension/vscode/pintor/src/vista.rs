//! Lienzo (tamaño y densidad), cámara y reloj, validados y empaquetados en el uniforme `Vista` de
//! los sombreadores.
//!
//! La cámara es la de `vista/camara.js` (su dueño, el ÚNICO sitio que sabe de perspectiva en JS):
//! aquí solo se recibe su matriz vista-proyección ya hecha, con la distancia al centro de la escena
//! y el radio de esta, y se valida. La proyección no se recalcula en Rust, así que los dos pintores
//! y el toque del ratón no pueden discrepar.

use bytemuck::{Pod, Zeroable};

use crate::ajustes::POS_BLOOM_DIVISOR;
use crate::error::{ErrorPintor, Resultado};

/// Densidad de píxeles máxima admitida: por encima no hay pantallas y sería un dato roto.
pub const DPR_MAX: f32 = 8.0;

/// Uniforme `Vista` tal cual lo ve el sombreador (`comun.wgsl`). 96 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct UniformeVista {
    /// Matriz vista-proyección de la cámara, por columnas.
    pub vp: [f32; 16],
    /// Tamaño del lienzo, px CSS.
    pub res: [f32; 2],
    /// Segundos que pone JS.
    pub tiempo: f32,
    /// Distancia de la cámara al centro de la escena (referencia de tamaño y de luz por profundidad).
    pub dist: f32,
    /// Radio de la escena: el ancho del volumen sobre el que se reparte la luz por profundidad.
    pub radio: f32,
    /// Relleno hasta múltiplo de 16 bytes. Son tres `f32` y no un arreglo porque en un uniforme
    /// WGSL un arreglo de `f32` se separa de 16 en 16.
    pub relleno0: f32,
    /// Relleno (ver `relleno0`).
    pub relleno1: f32,
    /// Relleno (ver `relleno0`).
    pub relleno2: f32,
}

/// Tamaño del lienzo en píxeles de dispositivo y su densidad. Invariante: lados de 1 al máximo
/// del dispositivo y densidad finita en (0, [`DPR_MAX`]].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lienzo {
    ancho_px: u32,
    alto_px: u32,
    dpr: f32,
}

impl Lienzo {
    /// Valida el tamaño. `lado_max` es el máximo de textura 2D del dispositivo.
    ///
    /// # Errors
    /// [`ErrorPintor::TopeSuperado`] si un lado es 0 o pasa de `lado_max`;
    /// [`ErrorPintor::DatoInvalido`] si la densidad no es finita o no está en (0, 8].
    pub fn nuevo(ancho_px: u32, alto_px: u32, dpr: f32, lado_max: u32) -> Resultado<Self> {
        for lado in [ancho_px, alto_px] {
            if lado == 0 || lado > lado_max {
                return Err(ErrorPintor::TopeSuperado {
                    que: "lado del lienzo (px)",
                    tope: lado_max as usize,
                    recibido: lado as usize,
                });
            }
        }
        if !(dpr.is_finite() && dpr > 0.0 && dpr <= DPR_MAX) {
            return Err(ErrorPintor::dato(
                "dpr",
                format!("{dpr} fuera de (0, {DPR_MAX}]"),
            ));
        }
        Ok(Self {
            ancho_px,
            alto_px,
            dpr,
        })
    }

    /// Ancho y alto en píxeles de dispositivo (los del lienzo y del objetivo de escena).
    pub fn px(&self) -> (u32, u32) {
        (self.ancho_px, self.alto_px)
    }

    /// Ancho y alto en px CSS.
    pub fn css(&self) -> [f32; 2] {
        [
            self.ancho_px as f32 / self.dpr,
            self.alto_px as f32 / self.dpr,
        ]
    }

    /// Tamaño del objetivo de resplandor: el lado CSS entre [`POS_BLOOM_DIVISOR`], redondeado
    /// hacia arriba y nunca 0.
    pub fn px_bloom(&self) -> (u32, u32) {
        let [w, h] = self.css();
        let lado = |v: f32| ((v / POS_BLOOM_DIVISOR as f32).ceil() as u32).max(1);
        (lado(w), lado(h))
    }
}

/// Cámara validada: matriz finita, distancia y radio positivos y finitos.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camara {
    matriz: [f32; 16],
    dist: f32,
    radio: f32,
}

impl Default for Camara {
    /// Identidad a distancia y radio 1, hasta que JS mande la suya.
    fn default() -> Self {
        let mut matriz = [0.0; 16];
        for i in 0..4 {
            if let Some(c) = matriz.get_mut(i * 5) {
                *c = 1.0;
            }
        }
        Self {
            matriz,
            dist: 1.0,
            radio: 1.0,
        }
    }
}

impl Camara {
    /// Valida la cámara que manda JS.
    ///
    /// # Errors
    /// [`ErrorPintor::DatoInvalido`] si la matriz no tiene 16 números finitos o si `dist` o `radio`
    /// no son finitos y positivos (una división entre ellos en el sombreador daría NaN).
    pub fn nueva(matriz: &[f32], dist: f32, radio: f32) -> Resultado<Self> {
        let matriz: [f32; 16] = matriz.try_into().map_err(|_| {
            ErrorPintor::dato(
                "matriz",
                format!("longitud {}, se esperaban 16", matriz.len()),
            )
        })?;
        if let Some((i, v)) = matriz.iter().enumerate().find(|(_, v)| !v.is_finite()) {
            return Err(ErrorPintor::dato(
                "matriz",
                format!("elemento {i}: {v} no es finito"),
            ));
        }
        for (campo, v) in [("dist", dist), ("radio", radio)] {
            if !(v.is_finite() && v > 0.0) {
                return Err(ErrorPintor::dato(
                    campo,
                    format!("{v} no es positivo y finito"),
                ));
            }
        }
        Ok(Self {
            matriz,
            dist,
            radio,
        })
    }
}

/// Valida el instante que pone JS, en segundos.
///
/// El reloj es de JS (criterio 39: mismo tiempo, mismo dibujo). Conviene que cuente desde que se
/// abre el mapa: en f32 la resolución a 1 hora es de 0,2 ms, de sobra para los impulsos.
///
/// # Errors
/// [`ErrorPintor::DatoInvalido`] si no es finito o es negativo.
pub fn tiempo(segundos: f64) -> Resultado<f32> {
    let t = segundos as f32;
    if t.is_finite() && t >= 0.0 {
        Ok(t)
    } else {
        Err(ErrorPintor::dato(
            "tiempo",
            format!("{segundos} no es un instante válido (finito y >= 0)"),
        ))
    }
}

/// Empaqueta el uniforme de un fotograma.
pub fn uniforme(lienzo: &Lienzo, c: &Camara, tiempo: f32) -> UniformeVista {
    UniformeVista {
        vp: c.matriz,
        res: lienzo.css(),
        tiempo,
        dist: c.dist,
        radio: c.radio,
        relleno0: 0.0,
        relleno1: 0.0,
        relleno2: 0.0,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn lienzo_valida_lados_y_densidad() {
        assert!(Lienzo::nuevo(1600, 1000, 1.0, 8192).is_ok());
        assert!(matches!(
            Lienzo::nuevo(0, 10, 1.0, 8192),
            Err(ErrorPintor::TopeSuperado { .. })
        ));
        assert!(matches!(
            Lienzo::nuevo(9000, 10, 1.0, 8192),
            Err(ErrorPintor::TopeSuperado { .. })
        ));
        for dpr in [0.0, -1.0, f32::NAN, f32::INFINITY, 9.0] {
            assert!(
                matches!(
                    Lienzo::nuevo(10, 10, dpr, 8192),
                    Err(ErrorPintor::DatoInvalido { .. })
                ),
                "{dpr}"
            );
        }
    }

    #[test]
    fn px_css_y_bloom() {
        let l = Lienzo::nuevo(3200, 2001, 2.0, 8192).unwrap();
        assert_eq!(l.css(), [1600.0, 1000.5]);
        assert_eq!(l.px_bloom(), (400, 251));
        assert_eq!(Lienzo::nuevo(1, 1, 1.0, 8).unwrap().px_bloom(), (1, 1));
    }

    #[test]
    fn camara_valida_matriz_distancia_y_radio() {
        let mut m = [0.0f32; 16];
        m[0] = 1.0;
        assert!(Camara::nueva(&m, 500.0, 120.0).is_ok());
        assert!(Camara::nueva(&m[..15], 500.0, 120.0).is_err(), "longitud");
        let mut nan = m;
        nan[7] = f32::NAN;
        assert!(Camara::nueva(&nan, 500.0, 120.0).is_err());
        for (d, r) in [
            (0.0, 1.0),
            (1.0, 0.0),
            (-1.0, 1.0),
            (f32::INFINITY, 1.0),
            (1.0, f32::NAN),
        ] {
            assert!(Camara::nueva(&m, d, r).is_err(), "{d} {r}");
        }
    }

    #[test]
    fn la_camara_por_defecto_es_la_identidad() {
        let c = Camara::default();
        let u = uniforme(&Lienzo::nuevo(10, 10, 1.0, 64).unwrap(), &c, 0.0);
        for (i, v) in u.vp.iter().enumerate() {
            assert_eq!(*v, if i % 5 == 0 { 1.0 } else { 0.0 }, "{i}");
        }
    }

    #[test]
    fn tiempo_valido() {
        assert_eq!(tiempo(3.0), Ok(3.0));
        for t in [-0.1, f64::NAN, f64::INFINITY] {
            assert!(tiempo(t).is_err());
        }
    }

    #[test]
    fn uniforme_en_px_css() {
        let l = Lienzo::nuevo(3200, 2000, 2.0, 8192).unwrap();
        let c = Camara::nueva(&Camara::default().matriz, 800.0, 90.0).unwrap();
        let u = uniforme(&l, &c, 1.5);
        assert_eq!(u.res, [1600.0, 1000.0]);
        assert_eq!(u.tiempo, 1.5);
        assert_eq!((u.dist, u.radio), (800.0, 90.0));
        assert_eq!(std::mem::size_of::<UniformeVista>(), 96);
    }
}
