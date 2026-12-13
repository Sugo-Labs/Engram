//! Conversiones de un valor JSON a cadena y a booleano con las reglas de JavaScript.

use crate::json::{numero_a_texto, Valor};

/// `String(valor)` de JavaScript para un valor salido de `JSON.parse`.
///
/// Por qué existe: los hooks interpolan campos de la entrada en claves de cerrojo
/// (`${sessionId}`) y el nombre del fichero es un hash de esa clave: un `session_id`
/// numérico o `null` debe producir EXACTAMENTE el mismo texto que Node o los dos
/// binarios no compartirían estado. Listas: elementos unidos por coma con `null`
/// como cadena vacía (`Array.prototype.join`); objetos: `[object Object]`.
pub fn a_cadena_js(valor: &Valor) -> String {
    match valor {
        Valor::Texto(t) => t.clone(),
        Valor::Numero(n) => numero_a_texto(*n),
        Valor::Booleano(b) => b.to_string(),
        Valor::Nulo => "null".to_string(),
        Valor::Lista(elementos) => elementos
            .iter()
            .map(|e| {
                if e.es_nulo() {
                    String::new()
                } else {
                    a_cadena_js(e)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Valor::Objeto(_) => "[object Object]".to_string(),
    }
}

/// Veracidad de JavaScript (`if (valor)`, `valor || x`): falsos son `null`, `false`,
/// `0`, `-0`, `NaN` y la cadena vacía; listas y objetos (aunque vacíos) son verdaderos.
pub fn es_verdadero_js(valor: &Valor) -> bool {
    match valor {
        Valor::Nulo => false,
        Valor::Booleano(b) => *b,
        Valor::Numero(n) => *n != 0.0 && !n.is_nan(),
        Valor::Texto(t) => !t.is_empty(),
        Valor::Lista(_) | Valor::Objeto(_) => true,
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    fn s(json: &str) -> String {
        a_cadena_js(&leer(json).unwrap())
    }

    #[test]
    fn cadenas_como_javascript() {
        assert_eq!(s("\"x\""), "x");
        assert_eq!(s("null"), "null");
        assert_eq!(s("5"), "5");
        assert_eq!(s("-0"), "0");
        assert_eq!(s("1.5e300"), "1.5e+300");
        assert_eq!(s("true"), "true");
        assert_eq!(s("[1,null,[2,3],\"a\"]"), "1,,2,3,a");
        assert_eq!(s("[]"), "");
        assert_eq!(s("{\"a\":1}"), "[object Object]");
    }

    #[test]
    fn veracidad_como_javascript() {
        let v = |j: &str| es_verdadero_js(&leer(j).unwrap());
        assert!(!v("null") && !v("false") && !v("0") && !v("-0") && !v("\"\""));
        assert!(v("[]") && v("{}") && v("\"0\"") && v("1") && v("true"));
    }
}
