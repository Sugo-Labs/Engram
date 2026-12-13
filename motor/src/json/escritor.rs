//! Escritor JSON compacto, idéntico byte a byte a `JSON.stringify(valor)` de Node.
//!
//! Reglas de `JSON.stringify` replicadas: sin espacios; escapes `\" \\ \b \f \n \r \t`
//! y `\u00xx` en minúscula para el resto de controles (< U+0020); el resto de
//! caracteres (incluidos U+007F, U+2028/2029 y los no ASCII) sin escapar; números
//! con el formato de JS y los no finitos como `null`.
//!
//! Puerta pública: [`escribir`].

use super::numero::numero_a_texto;
use super::{Valor, LIMITE_PROFUNDIDAD};
use crate::error::{ErrorJson, MotivoJson};

/// Serializa un valor en forma compacta.
///
/// # Errors
///
/// [`MotivoJson::ProfundidadExcedida`] si un valor construido a mano supera [`LIMITE_PROFUNDIDAD`]
/// (los que salen de `leer` nunca lo superan). Se devuelve en vez de recursar sin tope porque
/// desbordar la pila aborta el proceso.
pub fn escribir(valor: &Valor) -> Result<String, ErrorJson> {
    let mut salida = String::new();
    emitir(valor, 0, &mut salida)?;
    Ok(salida)
}

fn emitir(valor: &Valor, profundidad: usize, salida: &mut String) -> Result<(), ErrorJson> {
    match valor {
        Valor::Nulo => salida.push_str("null"),
        Valor::Booleano(true) => salida.push_str("true"),
        Valor::Booleano(false) => salida.push_str("false"),
        Valor::Numero(n) if n.is_finite() => salida.push_str(&numero_a_texto(*n)),
        // JSON.stringify(NaN | +-Infinity) === "null": JSON no puede representarlos.
        Valor::Numero(_) => salida.push_str("null"),
        Valor::Texto(t) => cadena(t, salida),
        Valor::Lista(elementos) => {
            comprobar(profundidad)?;
            salida.push('[');
            for (i, e) in elementos.iter().enumerate() {
                if i > 0 {
                    salida.push(',');
                }
                emitir(e, profundidad + 1, salida)?;
            }
            salida.push(']');
        }
        Valor::Objeto(objeto) => {
            comprobar(profundidad)?;
            salida.push('{');
            for (i, (clave, v)) in objeto.iter().enumerate() {
                if i > 0 {
                    salida.push(',');
                }
                cadena(clave, salida);
                salida.push(':');
                emitir(v, profundidad + 1, salida)?;
            }
            salida.push('}');
        }
    }
    Ok(())
}

/// Serializa con sangría de dos espacios: `JSON.stringify(valor, null, 2)`.
///
/// Por qué aquí: es la forma de las respuestas JSON de las herramientas (`jsonResponse` de Node)
/// y de los ficheros de ajustes del instalador; un solo dueño evita dos sangrados que deriven.
/// Las colecciones vacías salen como `[]` y `{}`, sin saltos, igual que en JavaScript.
///
/// # Errors
/// [`MotivoJson::ProfundidadExcedida`] con la misma cota que [`escribir`].
pub fn escribir_sangrado(valor: &Valor) -> Result<String, ErrorJson> {
    let mut salida = String::new();
    sangrar(valor, 0, &mut salida)?;
    Ok(salida)
}

fn sangrar(valor: &Valor, nivel: usize, salida: &mut String) -> Result<(), ErrorJson> {
    let margen = |n: usize| "  ".repeat(n);
    match valor {
        Valor::Lista(items) if !items.is_empty() => {
            comprobar(nivel)?;
            salida.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                salida.push_str(&margen(nivel + 1));
                sangrar(item, nivel + 1, salida)?;
                if i + 1 < items.len() {
                    salida.push(',');
                }
                salida.push('\n');
            }
            salida.push_str(&margen(nivel));
            salida.push(']');
        }
        Valor::Objeto(o) if !o.is_empty() => {
            comprobar(nivel)?;
            salida.push_str("{\n");
            let total = o.len();
            for (i, (clave, v)) in o.iter().enumerate() {
                salida.push_str(&margen(nivel + 1));
                cadena(clave, salida);
                salida.push_str(": ");
                sangrar(v, nivel + 1, salida)?;
                if i + 1 < total {
                    salida.push(',');
                }
                salida.push('\n');
            }
            salida.push_str(&margen(nivel));
            salida.push('}');
        }
        otro => emitir(otro, nivel, salida)?,
    }
    Ok(())
}

fn comprobar(profundidad: usize) -> Result<(), ErrorJson> {
    if profundidad >= LIMITE_PROFUNDIDAD {
        return Err(ErrorJson {
            motivo: MotivoJson::ProfundidadExcedida,
            posicion: 0,
        });
    }
    Ok(())
}

fn cadena(texto: &str, salida: &mut String) {
    salida.push('"');
    for c in texto.chars() {
        match c {
            '"' => salida.push_str("\\\""),
            '\\' => salida.push_str("\\\\"),
            '\u{8}' => salida.push_str("\\b"),
            '\u{c}' => salida.push_str("\\f"),
            '\n' => salida.push_str("\\n"),
            '\r' => salida.push_str("\\r"),
            '\t' => salida.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                // \u00xx en minúscula, como V8.
                salida.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => salida.push(c),
        }
    }
    salida.push('"');
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::{leer, Objeto};

    fn e(v: &Valor) -> String {
        escribir(v).unwrap()
    }

    #[test]
    fn escalares() {
        assert_eq!(e(&Valor::Nulo), "null");
        assert_eq!(e(&Valor::Booleano(true)), "true");
        assert_eq!(e(&Valor::Numero(-0.0)), "0");
        assert_eq!(e(&Valor::Numero(1e21)), "1e+21");
        assert_eq!(e(&Valor::Numero(f64::NAN)), "null");
        assert_eq!(e(&Valor::Numero(f64::INFINITY)), "null");
    }

    #[test]
    fn escapes() {
        let t =
            Valor::Texto("a\"\\\u{8}\u{c}\n\r\t\u{0}\u{1f}\u{7f}\u{2028}\u{e9}\u{1F600}".into());
        assert_eq!(
            e(&t),
            "\"a\\\"\\\\\\b\\f\\n\\r\\t\\u0000\\u001f\u{7f}\u{2028}\u{e9}\u{1F600}\""
        );
    }

    #[test]
    fn ida_y_vuelta_compacta() {
        let origen = r#"{ "b" : [ 1 , 2.50 , "x" ] , "1" : null , "a":{ } }"#;
        assert_eq!(
            e(&leer(origen).unwrap()),
            r#"{"1":null,"b":[1,2.5,"x"],"a":{}}"#
        );
    }

    #[test]
    fn profundidad_a_mano() {
        let mut v = Valor::Nulo;
        for _ in 0..LIMITE_PROFUNDIDAD + 1 {
            v = Valor::Lista(vec![v]);
        }
        assert_eq!(
            escribir(&v).unwrap_err().motivo,
            MotivoJson::ProfundidadExcedida
        );
        let mut o = Objeto::new();
        o.insertar("k", Valor::Nulo);
        assert_eq!(e(&Valor::Objeto(o)), r#"{"k":null}"#);
    }
}
