//! Reloj y aleatoriedad INYECTABLES de la lógica pura de la colmena.
//!
//! Por qué rasgos y no llamadas directas a `compat_js::ahora_ms` o a `cifra`: la máquina de
//! reconexión y el carnet vigente reparten esperas con jitter y juzgan caducidades; para
//! probarlas (miles de casos con semilla fija, contra el Node real) el tiempo y el azar tienen
//! que poder fijarse desde fuera. Es capa fría (una llamada por intento de conexión o por firma),
//! así que `dyn Trait` no cuesta nada. La fuente de tiempo del producto es una sola
//! (`compat_js::ahora_ms`); aquí solo se envuelve.
//!
//! Puerta pública: [`Reloj`], [`Azar`], [`RelojDelSistema`], [`InstanteFijo`] y [`AzarDelSistema`]
//! (y [`Reloj`] para [`Momento`]).

use crate::cifra::bytes_aleatorios;
use crate::colmena::rele::sesion::Momento;
use crate::compat_js::ahora_ms;

/// Fuente de tiempo en milisegundos desde la época (`Date.now()`); los plazos los reparte quien
/// la maneja.
pub trait Reloj {
    /// Milisegundos desde la época Unix.
    fn ahora_ms(&mut self) -> i64;

    /// Pared y monotónico en UNA lectura: la pared para fechas (el `exp` de un carnet), el
    /// monotónico para esperas (el retroceso del carnet), que un salto del reloj del sistema no
    /// debe alargar ni acortar.
    ///
    /// Por defecto el monotónico es la propia pared (un instante anterior a la época da 0): vale
    /// para los relojes guionizados de las pruebas, que no saltan, y conserva su número de
    /// lecturas. El producto pasa un [`Momento`] leído de los dos relojes de verdad.
    fn momento(&mut self) -> Momento {
        let pared_ms = self.ahora_ms();
        Momento {
            monotono_ms: u64::try_from(pared_ms).unwrap_or(0),
            pared_ms,
        }
    }
}

/// Un momento ya leído es un reloj parado en él (como [`InstanteFijo`], con los dos relojes).
impl Reloj for Momento {
    fn ahora_ms(&mut self) -> i64 {
        self.pared_ms
    }

    fn momento(&mut self) -> Momento {
        *self
    }
}

/// Fuente de aleatoriedad uniforme en `[0, 1)` (`Math.random()`), para el jitter de los
/// reintentos.
pub trait Azar {
    /// Un número en `[0, 1)`.
    fn unidad(&mut self) -> f64;
}

/// El reloj del sistema.
#[derive(Debug, Clone, Copy, Default)]
pub struct RelojDelSistema;

impl Reloj for RelojDelSistema {
    fn ahora_ms(&mut self) -> i64 {
        ahora_ms()
    }
}

/// Un reloj parado en un instante ya leído. Lo usa quien recibe el momento de fuera (la sesión del
/// relé, que es pura) para pedir a otro dueño un juicio en ESE instante y no en otro: leer el
/// reloj dos veces en un mismo paso podría partir una decisión entre dos momentos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstanteFijo(pub i64);

impl Reloj for InstanteFijo {
    fn ahora_ms(&mut self) -> i64 {
        self.0
    }
}

/// El generador del sistema operativo (el mismo que usa la cifra).
///
/// Si el sistema no pudiera dar bytes devuelve `0.5` (jitter neutro: ni adelanta ni retrasa el
/// reintento) y cuenta el fallo en [`AzarDelSistema::fallos`]: un jitter degradado no debe
/// tumbar la reconexión, pero tampoco pasar inadvertido.
#[derive(Debug, Clone, Copy, Default)]
pub struct AzarDelSistema {
    /// Veces que el sistema no pudo dar bytes aleatorios.
    pub fallos: u64,
}

impl Azar for AzarDelSistema {
    fn unidad(&mut self) -> f64 {
        match bytes_aleatorios(8) {
            Ok(b) => {
                let mut crudo = [0u8; 8];
                crudo.copy_from_slice(&b);
                // 53 bits: los que caben exactos en la mantisa de un `f64`, como `Math.random()`.
                (u64::from_le_bytes(crudo) >> 11) as f64 / 9_007_199_254_740_992.0
            }
            Err(_) => {
                self.fallos = self.fallos.saturating_add(1);
                0.5
            }
        }
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_azar_del_sistema_esta_en_el_intervalo() {
        let mut a = AzarDelSistema::default();
        for _ in 0..1000 {
            let x = a.unidad();
            assert!((0.0..1.0).contains(&x), "{x}");
        }
        assert_eq!(a.fallos, 0);
    }

    #[test]
    fn el_reloj_del_sistema_avanza() {
        let mut r = RelojDelSistema;
        let a = r.ahora_ms();
        assert!(a > 1_700_000_000_000);
        assert!(r.ahora_ms() >= a);
    }
}
