//! El veredicto de una propiedad y su presentación (porte de `report` de
//! `bin/test-metamorphic.js`).
//!
//! Puerta pública: [`Veredicto`].

use crate::compat_js::redondear_js;

/// Notas que se imprimen como máximo por propiedad: las demás se resumen en el recuento.
const NOTAS_VISIBLES: usize = 8;

/// Cuántos casos de una propiedad cumplen su relación invariante.
#[derive(Debug, Clone, PartialEq)]
pub struct Veredicto {
    /// Título de la propiedad.
    pub nombre: &'static str,
    /// Casos que cumplen.
    pub cumplen: usize,
    /// Casos evaluados.
    pub total: usize,
    /// Qué falló (o datos informativos), en el orden en que se detectaron.
    pub notas: Vec<String>,
}

impl Veredicto {
    /// Porcentaje de cumplimiento redondeado (0 si no hubo casos).
    pub fn porcentaje(&self) -> i64 {
        if self.total == 0 {
            0
        } else {
            redondear_js(100.0 * self.cumplen as f64 / self.total as f64) as i64
        }
    }

    /// El bloque de texto de la propiedad.
    pub fn texto(&self) -> String {
        let mut t = format!(
            "\n■ {}\n   {}/{} cumplen ({}%)\n",
            self.nombre,
            self.cumplen,
            self.total,
            self.porcentaje()
        );
        for n in self.notas.iter().take(NOTAS_VISIBLES) {
            t.push_str(&format!("     · {n}\n"));
        }
        t
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn el_texto_lleva_porcentaje_y_recorta_las_notas() {
        let v = Veredicto {
            nombre: "x",
            cumplen: 2,
            total: 3,
            notas: (0..10).map(|i| format!("n{i}")).collect(),
        };
        let t = v.texto();
        assert!(t.contains("2/3 cumplen (67%)"));
        assert!(t.contains("· n7") && !t.contains("· n8"));
        let vacio = Veredicto {
            nombre: "y",
            cumplen: 0,
            total: 0,
            notas: vec![],
        };
        assert_eq!(vacio.porcentaje(), 0);
    }
}
