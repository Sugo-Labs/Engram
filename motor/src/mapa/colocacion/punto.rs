//! El punto (y vector) del espacio del mapa: único tipo de coordenadas de la colocación, del
//! guardado y de la respuesta.
//!
//! Lleva su aritmética (suma, resta, producto por un escalar, producto escalar y norma) para que
//! nadie la reescriba coordenada a coordenada. Solo usa suma, resta, producto, división y raíz
//! cuadrada: la colocación tiene que ser determinista bit a bit y las funciones transcendentes
//! cambian de bits entre bibliotecas del sistema.

use std::ops::{Add, AddAssign, Div, Mul, Sub, SubAssign};

/// Un punto del espacio del mapa, o el vector entre dos (desplazamiento, fuerza, velocidad).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Punto {
    /// Abscisa.
    pub x: f64,
    /// Ordenada.
    pub y: f64,
    /// Profundidad.
    pub z: f64,
}

impl Punto {
    /// El origen (y el vector nulo).
    pub const ORIGEN: Punto = Punto {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };

    /// Punto de coordenadas `(x, y, z)`.
    pub const fn nuevo(x: f64, y: f64, z: f64) -> Punto {
        Punto { x, y, z }
    }

    /// Producto escalar.
    pub fn escalar(self, otro: Punto) -> f64 {
        self.x * otro.x + self.y * otro.y + self.z * otro.z
    }

    /// Cuadrado de la norma (sin raíz: es lo que se compara en los lazos calientes).
    pub fn norma2(self) -> f64 {
        self.escalar(self)
    }

    /// Norma euclídea.
    pub fn norma(self) -> f64 {
        self.norma2().sqrt()
    }

    /// Distancia euclídea a `otro`.
    pub fn distancia(self, otro: Punto) -> f64 {
        (self - otro).norma()
    }

    /// Las tres coordenadas, en orden `x, y, z`.
    pub fn coordenadas(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }

    /// Cada coordenada redondeada con `f` (p. ej. a milésimas, con el redondeo de su dueño).
    pub fn con_cada(self, f: impl Fn(f64) -> f64) -> Punto {
        Punto::nuevo(f(self.x), f(self.y), f(self.z))
    }
}

impl Add for Punto {
    type Output = Punto;
    fn add(self, o: Punto) -> Punto {
        Punto::nuevo(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}

impl Sub for Punto {
    type Output = Punto;
    fn sub(self, o: Punto) -> Punto {
        Punto::nuevo(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}

impl Mul<f64> for Punto {
    type Output = Punto;
    fn mul(self, k: f64) -> Punto {
        Punto::nuevo(self.x * k, self.y * k, self.z * k)
    }
}

impl Div<f64> for Punto {
    type Output = Punto;
    fn div(self, k: f64) -> Punto {
        Punto::nuevo(self.x / k, self.y / k, self.z / k)
    }
}

impl AddAssign for Punto {
    fn add_assign(&mut self, o: Punto) {
        *self = *self + o;
    }
}

impl SubAssign for Punto {
    fn sub_assign(&mut self, o: Punto) {
        *self = *self - o;
    }
}
