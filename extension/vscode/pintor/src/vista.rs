//! Lienzo (tamaño y densidad), transformación mapa→pantalla y reloj, validados y empaquetados en
//! el uniforme `Vista` de los sombreadores.
//!
//! La transformación es la de `vista/geometria.js` (su dueño), sin recalcularla: pantalla =
//! mapa * escala + (ox, oy), en px CSS. JS manda además la escala de encaje (la que muestra el
//! mapa entero) para que el factor de tamaño de cuerpos y fibras no dependa de la caja del mapa:
//! el encaje es de `geometria.js`, aquí solo se lee.

use bytemuck::{Pod, Zeroable};

use crate::ajustes::{POS_BLOOM_DIVISOR, ZOOM_EXPONENTE, ZOOM_RELATIVO_MIN};
use crate::error::{ErrorPintor, Resultado};

/// Densidad de píxeles máxima admitida: por encima no hay pantallas y sería un dato roto.
pub const DPR_MAX: f32 = 8.0;

/// Uniforme `Vista` tal cual lo ve el sombreador (`comun.wgsl`). 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct UniformeVista {
    /// Tamaño del lienzo, px CSS.
    pub res: [f32; 2],
    /// Desplazamiento (ox, oy), px CSS.
    pub desplaz: [f32; 2],
    /// px CSS por unidad de mapa.
    pub escala: f32,
    /// Factor de tamaño con la ampliación (ver [`factor_ampliacion`]).
    pub zf: f32,
    /// Segundos que pone JS.
    pub tiempo: f32,
    /// Relleno hasta múltiplo de 16 bytes.
    pub relleno: f32,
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

/// Transformación mapa→pantalla validada: escalas positivas y todo finito en f32.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transformacion {
    escala: f32,
    ox: f32,
    oy: f32,
    escala_encaje: f32,
}

impl Default for Transformacion {
    /// Identidad (un px por unidad de mapa), hasta que JS mande la suya.
    fn default() -> Self {
        Self {
            escala: 1.0,
            ox: 0.0,
            oy: 0.0,
            escala_encaje: 1.0,
        }
    }
}

impl Transformacion {
    /// Valida la transformación que manda JS (en f64, como la guarda `geometria.js`).
    ///
    /// # Errors
    /// [`ErrorPintor::DatoInvalido`] si algún valor no es finito en f32 o alguna escala no es positiva.
    pub fn nueva(escala: f64, ox: f64, oy: f64, escala_encaje: f64) -> Resultado<Self> {
        let finito = |campo: &'static str, v: f64| -> Resultado<f32> {
            let f = v as f32;
            if f.is_finite() {
                Ok(f)
            } else {
                Err(ErrorPintor::dato(campo, format!("{v} no es finito en f32")))
            }
        };
        let positivo = |campo: &'static str, v: f64| -> Resultado<f32> {
            let f = finito(campo, v)?;
            if f > 0.0 {
                Ok(f)
            } else {
                Err(ErrorPintor::dato(campo, format!("{v} no es positiva")))
            }
        };
        Ok(Self {
            escala: positivo("escala", escala)?,
            ox: finito("ox", ox)?,
            oy: finito("oy", oy)?,
            escala_encaje: positivo("escalaEncaje", escala_encaje)?,
        })
    }
}

/// Factor de tamaño de cuerpos y fibras: crece con la potencia [`ZOOM_EXPONENTE`] de la escala
/// relativa al encaje (1 con el mapa entero).
pub fn factor_ampliacion(t: &Transformacion) -> f32 {
    let relativa =
        (f64::from(t.escala) / f64::from(t.escala_encaje)).max(f64::from(ZOOM_RELATIVO_MIN));
    relativa.powf(f64::from(ZOOM_EXPONENTE)) as f32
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
pub fn uniforme(lienzo: &Lienzo, t: &Transformacion, tiempo: f32) -> UniformeVista {
    UniformeVista {
        res: lienzo.css(),
        desplaz: [t.ox, t.oy],
        escala: t.escala,
        zf: factor_ampliacion(t),
        tiempo,
        relleno: 0.0,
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
    fn transformacion_y_factor() {
        let t = Transformacion::nueva(4.0, 10.0, -5.0, 0.5).unwrap();
        // 8 veces el encaje -> 8^0,6.
        assert!((factor_ampliacion(&t) - 8f32.powf(0.6)).abs() < 1e-5);
        let encaje = Transformacion::nueva(0.5, 0.0, 0.0, 0.5).unwrap();
        assert_eq!(factor_ampliacion(&encaje), 1.0);
        for (e, ox, enc) in [
            (0.0, 0.0, 1.0),
            (1.0, f64::NAN, 1.0),
            (1.0, 0.0, -1.0),
            (1e300, 0.0, 1.0),
        ] {
            assert!(Transformacion::nueva(e, ox, 0.0, enc).is_err());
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
        let u = uniforme(&l, &Transformacion::default(), 1.5);
        assert_eq!(u.res, [1600.0, 1000.0]);
        assert_eq!(u.tiempo, 1.5);
        assert_eq!(std::mem::size_of::<UniformeVista>(), 32);
    }
}
