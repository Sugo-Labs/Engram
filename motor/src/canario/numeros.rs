//! Redondeos del análisis del canario: `Math.round(x * 10^n) / 10^n` de las funciones `round1`,
//! `round2` y `round3` de `bin/analyze-hook-log.js`, con el `Math.round` de JavaScript (los empates
//! suben hacia +∞, no se alejan del cero). Un solo dueño para que el informe, el JSON y el
//! diario de `pulso` redondeen igual.

use crate::compat_js::redondear_js;
use crate::json::Valor;

/// Redondea a `decimales` cifras como `Math.round(x * 10^n) / 10^n`.
pub fn redondear(x: f64, decimales: i32) -> f64 {
    let f = 10f64.powi(decimales);
    redondear_js(x * f) / f
}

/// `round3` de Node en JSON: `null` si el resultado no es un número (`Number.isNaN`).
pub fn r3_json(x: f64) -> Valor {
    let r = redondear(x, 3);
    if r.is_nan() {
        Valor::Nulo
    } else {
        Valor::Numero(r)
    }
}

/// Un opcional numérico como JSON (`null` si falta).
pub fn opcional_json(x: Option<f64>) -> Valor {
    x.map_or(Valor::Nulo, Valor::Numero)
}

/// Un entero (conteo) como número JSON.
pub fn conteo(n: usize) -> Valor {
    Valor::Numero(n as f64)
}
