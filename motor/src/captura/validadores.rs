//! Validadores de entrada compartidos por los transportes MCP y REST (porte de
//! `src/validators.js`).
//!
//! Por qué una sola pieza: el REST de Node validaba más flojo que el MCP (solo comprobaba que el
//! `id` fuese «verdadero»), así que aceptaba textos y rangos que el MCP rechazaba y permitía
//! borrar o corregir memorias con un `id` inválido. Un único punto de verdad evita esa
//! divergencia entre transportes.
//!
//! Los errores llevan el mensaje en español que cada servidor traduce a su formato de respuesta.
//!
//! Puerta pública: [`afirmar_entero_positivo`], [`afirmar_texto_no_vacio`].

use crate::compat_js::{es_entero_js, recortar_js};
use crate::error::ErrorCaptura;
use crate::json::Valor;

/// Verifica que `valor` es un entero mayor o igual que 1 y lo devuelve (`Number.isInteger`: un
/// número finito sin parte fraccionaria; `1e300` lo es, como en JavaScript).
///
/// # Errors
///
/// [`ErrorCaptura::EnteroNoPositivo`] si `valor` no es un entero mayor o igual que 1.
pub fn afirmar_entero_positivo(valor: &Valor, nombre: &str) -> Result<f64, ErrorCaptura> {
    match valor {
        Valor::Numero(n) if es_entero_js(*n) && *n >= 1.0 => Ok(*n),
        _ => Err(ErrorCaptura::EnteroNoPositivo {
            nombre: nombre.to_string(),
        }),
    }
}

/// Verifica que `valor` es una cadena con contenido (el recorte es el `trim` de JavaScript) y
/// la devuelve SIN recortar.
///
/// # Errors
///
/// [`ErrorCaptura::TextoObligatorio`] si `valor` no es texto o está vacío o solo tiene espacios.
pub fn afirmar_texto_no_vacio<'a>(valor: &'a Valor, nombre: &str) -> Result<&'a str, ErrorCaptura> {
    match valor {
        Valor::Texto(t) if !recortar_js(t).is_empty() => Ok(t),
        _ => Err(ErrorCaptura::TextoObligatorio {
            nombre: nombre.to_string(),
        }),
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn enteros_positivos() {
        assert_eq!(afirmar_entero_positivo(&Valor::Numero(3.0), "id"), Ok(3.0));
        for malo in [
            Valor::Numero(0.0),
            Valor::Numero(1.5),
            Valor::Numero(-2.0),
            Valor::Numero(f64::NAN),
            Valor::Texto("3".into()),
            Valor::Nulo,
        ] {
            let e = afirmar_entero_positivo(&malo, "id").unwrap_err();
            assert_eq!(e.to_string(), "id debe ser un entero positivo");
        }
    }

    #[test]
    fn textos_no_vacios() {
        let v = Valor::Texto(" x ".into());
        assert_eq!(afirmar_texto_no_vacio(&v, "lesson"), Ok(" x "));
        let e = afirmar_texto_no_vacio(&Valor::Texto("\u{FEFF} \n".into()), "lesson").unwrap_err();
        assert_eq!(e.to_string(), "lesson es obligatorio (string)");
    }
}
