//! Recuento de compactaciones de contexto (parte de `analyzeSessionHygiene` de
//! `bin/analyze-hook-log.js`): los eventos `precompact` del registro, por disparador.
//!
//! Muchas compactaciones automáticas delatan sesiones que se alargan hasta que el cliente las
//! corta.
//!
//! Puerta pública: [`analizar`], [`Compactaciones`].

use super::numeros::conteo;
use super::registro::texto;
use crate::hooks::canario::CAMPO_TIPO;
use crate::json::{objeto, Valor};

/// Compactaciones contadas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Compactaciones {
    /// Todas.
    pub total: usize,
    /// Pedidas por el usuario.
    pub manual: usize,
    /// Automáticas (tardías).
    pub auto: usize,
}

impl Compactaciones {
    /// Claves `total`, `manual` y `auto`.
    pub fn a_json(&self) -> Valor {
        objeto([
            ("total", conteo(self.total)),
            ("manual", conteo(self.manual)),
            ("auto", conteo(self.auto)),
        ])
    }
}

/// Cuenta los eventos `precompact` del registro (hook y observacionales mezclados). Un disparador
/// desconocido cuenta solo en el total.
pub fn analizar(eventos: &[&Valor]) -> Compactaciones {
    let mut c = Compactaciones::default();
    for ev in eventos {
        if texto(ev, CAMPO_TIPO) != Some("precompact") {
            continue;
        }
        c.total += 1;
        match texto(ev, "trigger") {
            Some("manual") => c.manual += 1,
            Some("auto") => c.auto += 1,
            _ => {}
        }
    }
    c
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    #[test]
    fn solo_cuentan_las_compactaciones_y_cada_una_por_su_disparador() {
        let l = |s: &str| leer(s).unwrap();
        let ev = [
            l(r#"{"type":"precompact","session_id":"a","trigger":"auto"}"#),
            l(r#"{"type":"precompact","session_id":"a","trigger":"manual"}"#),
            l(r#"{"type":"precompact","session_id":"b","trigger":"auto"}"#),
            l(r#"{"type":"precompact","trigger":null}"#),
            l(r#"{"type":"session_end","session_id":"c"}"#),
            l(r#"{"trigger":"auto"}"#),
        ];
        let refs: Vec<&Valor> = ev.iter().collect();
        assert_eq!(
            analizar(&refs),
            Compactaciones {
                total: 4,
                manual: 1,
                auto: 2
            }
        );
    }
}
