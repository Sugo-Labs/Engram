//! Azar reproducible: generador SplitMix64 de semilla fija.
//!
//! Único dueño del azar DETERMINISTA del motor: con la misma semilla da la misma secuencia en
//! cualquier equipo y en cualquier ejecución. Lo piden aquí el bootstrap de la evaluación (para
//! que dos corridas del mismo banco den el mismo intervalo) y la colocación del mapa (para que la
//! posición de partida de un nodo dependa solo de su id).
//!
//! No sirve para nada que deba ser impredecible (claves, nonces, retos): ese azar sale del sistema
//! operativo y vive en [`crate::cifra`].
//!
//! Puerta pública: [`Azar`].

/// Incremento de SplitMix64 (parte fraccionaria de la razón áurea en 64 bits).
const GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// 2^-53: paso entre dos valores consecutivos de [`Azar::real`].
const PASO_53: f64 = 1.0 / 9_007_199_254_740_992.0;

/// Generador SplitMix64: estado de 64 bits, periodo 2^64 y buena mezcla incluso con semillas
/// consecutivas, que es justo el caso de sembrar con ids de memoria.
#[derive(Debug, Clone)]
pub struct Azar(u64);

impl Azar {
    /// Generador con `semilla` como estado inicial. Cualquier valor vale (también el 0).
    pub fn nuevo(semilla: u64) -> Self {
        Azar(semilla)
    }

    /// Siguiente valor de 64 bits de la secuencia.
    pub fn siguiente(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(GAMMA);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Índice uniforme en `[0, n)`; con `n = 0` devuelve 0 (no hay índice que dar y no se entra
    /// en pánico).
    pub fn indice(&mut self, n: usize) -> usize {
        // Módulo sobre 64 bits: el sesgo con n de miles es del orden de 1e-16, irrelevante aquí.
        // El resto es menor que n, así que vuelve a caber en `usize` sin pérdida.
        self.siguiente()
            .checked_rem(n as u64)
            .map_or(0, |resto| resto as usize)
    }

    /// Real uniforme en `[0, 1)`, con los 53 bits altos del siguiente valor: todos los resultados
    /// son exactos en `f64` (sin redondeo), así que la secuencia es la misma en cualquier equipo.
    pub fn real(&mut self) -> f64 {
        (self.siguiente() >> 11) as f64 * PASO_53
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn reproduce_el_vector_conocido_de_splitmix64() {
        // Primeros valores de SplitMix64 con semilla 0 (implementación de referencia de Vigna).
        let mut azar = Azar::nuevo(0);
        assert_eq!(azar.siguiente(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(azar.siguiente(), 0x6E78_9E6A_A1B9_65F4);
    }

    #[test]
    fn la_misma_semilla_da_la_misma_secuencia() {
        let (mut a, mut b) = (Azar::nuevo(42), Azar::nuevo(42));
        for _ in 0..100 {
            assert_eq!(a.siguiente(), b.siguiente());
        }
    }

    #[test]
    fn indice_y_real_quedan_en_su_rango() {
        let mut azar = Azar::nuevo(7);
        for _ in 0..1000 {
            assert!(azar.indice(13) < 13);
            let r = azar.real();
            assert!((0.0..1.0).contains(&r));
        }
        assert_eq!(azar.indice(0), 0);
        assert_eq!(azar.indice(1), 0);
    }
}
