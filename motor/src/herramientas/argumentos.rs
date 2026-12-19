//! Conversión de los argumentos JSON de una herramienta a valores con tipo, con la semántica de
//! JavaScript que los manejadores de Node aplicaban al desestructurar `args`.
//!
//! Por qué un módulo común: las cinco herramientas que reciben ids comparten la misma regla
//! (`Number.isInteger(x) && x >= 1`), y las que reciben textos opcionales, el mismo rechazo de los
//! tipos ajenos al esquema. Cada herramienta convierte sus argumentos UNA vez, al entrar, y luego
//! trabaja con tipos; los mensajes de error los pone ella (son los de Node, distintos por campo).
//!
//! Tipos ajenos al esquema (divergencia DH-1): donde el esquema publicado dice
//! «texto» y llega un número, un booleano o un objeto, Node lo guardaba tal cual en una columna de
//! texto (o reventaba en `better-sqlite3` con un booleano). Aquí se rechaza con
//! ``<herramienta>: el parámetro `<campo>` debe ser texto.`` antes de tocar nada (el prefijo lo pone
//! cada herramienta, como el resto de sus errores).
//!
//! Ids «obligatorios» (`pending`; Node lo hacía también en `edit_preference` y `delete_preference`, retiradas en la 5.1.0): Node hacía `if (!id)` y
//! luego buscaba la fila con el valor tal cual; un número que no es id válido simplemente no tenía
//! fila. Otro tipo (texto, booleano, objeto) es DH-1: se rechaza como «debe ser un número».
//!
//! Puerta pública: [`IdJs`], [`id_js`], [`numero_o_nan`], [`texto_opcional`], [`entidades`],
//! [`debe_ser_texto`], [`debe_ser_numero`], [`IdObligatorio`], [`id_obligatorio`].

pub use crate::almacen::IdJs;
use crate::almacen::IdMemoria;
use crate::compat_js::{a_cadena_js, es_verdadero_js};
use crate::json::Valor;

/// `Number.isInteger(x) && x >= 1` de un argumento (falta o no número: [`IdJs::NoEntero`]),
/// con la clasificación del dueño del id.
pub fn id_js(v: Option<&Valor>) -> IdJs {
    match v {
        Some(Valor::Numero(x)) => IdMemoria::clasificar_js(*x),
        _ => IdJs::NoEntero,
    }
}

/// Un id obligatorio clasificado como lo veía Node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdObligatorio {
    /// Falso para JS (`!id`: ausente, `null`, `0`, `false`, `""`).
    Falta,
    /// Verdadero pero no es un número (DH-1).
    NoEsNumero,
    /// Un número sin fila posible (no entero, negativo o ≥ 2^63).
    SinFila,
    /// Un id que puede existir.
    Id(IdMemoria),
}

/// Clasifica un id obligatorio (ver la cabecera).
pub fn id_obligatorio(v: Option<&Valor>) -> IdObligatorio {
    match v {
        None => IdObligatorio::Falta,
        Some(x) if !es_verdadero_js(x) => IdObligatorio::Falta,
        Some(Valor::Numero(n)) => match IdMemoria::clasificar_js(*n) {
            IdJs::Valido(id) => IdObligatorio::Id(id),
            IdJs::NoEntero | IdJs::Inexistente(_) => IdObligatorio::SinFila,
        },
        Some(_) => IdObligatorio::NoEsNumero,
    }
}

/// El número tal cual, o `NaN` si no lo es: lo que ven las funciones del almacén que validan un
/// `Number` de Node (un texto o un `null` nunca pasan su `Number.isInteger` ni su `typeof`).
pub fn numero_o_nan(v: Option<&Valor>) -> f64 {
    v.and_then(Valor::como_numero).unwrap_or(f64::NAN)
}

/// Mensaje de DH-1 para un campo de texto que llegó con otro tipo (sin el prefijo de la
/// herramienta).
pub fn debe_ser_texto(campo: &str) -> String {
    format!("el parámetro `{campo}` debe ser texto.")
}

/// Mensaje de DH-1 para un campo numérico que llegó con otro tipo (sin el prefijo).
pub fn debe_ser_numero(campo: &str) -> String {
    format!("el parámetro `{campo}` debe ser un número.")
}

/// Campo de texto opcional: ausente o `null` es `None` (el `?? null` de Node); un texto es
/// `Some`; cualquier otro tipo es el error de DH-1.
///
/// # Errors
/// El mensaje de [`debe_ser_texto`].
pub fn texto_opcional(args: &Valor, campo: &str) -> Result<Option<String>, String> {
    match args.campo(campo) {
        None | Some(Valor::Nulo) => Ok(None),
        Some(Valor::Texto(t)) => Ok(Some(t.clone())),
        Some(_) => Err(debe_ser_texto(campo)),
    }
}

/// `Array.isArray(entities) ? entities : undefined`, con cada elemento como `String(x)` y sin los
/// `null` (lo que hace el grafo de Node al guardarlas: `if (raw == null) continue`).
pub fn entidades(args: &Valor) -> Option<Vec<String>> {
    args.campo("entities")
        .and_then(Valor::como_lista)
        .map(|l| l.iter().filter(|v| !v.es_nulo()).map(a_cadena_js).collect())
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    #[test]
    fn ids_como_node() {
        assert!(matches!(id_js(Some(&Valor::Numero(3.0))), IdJs::Valido(i) if i.valor() == 3));
        for malo in [
            None,
            Some(Valor::Numero(0.0)),
            Some(Valor::Numero(1.5)),
            Some(Valor::Texto("3".into())),
            Some(Valor::Nulo),
        ] {
            assert_eq!(id_js(malo.as_ref()), IdJs::NoEntero);
        }
        assert_eq!(id_js(Some(&Valor::Numero(1e300))), IdJs::Inexistente(1e300));
    }

    #[test]
    fn ids_obligatorios() {
        let caso = |t: &str| id_obligatorio(leer(t).ok().as_ref());
        assert_eq!(caso("0"), IdObligatorio::Falta);
        assert_eq!(caso("null"), IdObligatorio::Falta);
        assert_eq!(caso("\"\""), IdObligatorio::Falta);
        assert_eq!(caso("\"5\""), IdObligatorio::NoEsNumero);
        assert_eq!(caso("true"), IdObligatorio::NoEsNumero);
        assert_eq!(caso("-2"), IdObligatorio::SinFila);
        assert_eq!(caso("1.5"), IdObligatorio::SinFila);
        assert_eq!(caso("1e300"), IdObligatorio::SinFila);
        assert!(matches!(caso("7"), IdObligatorio::Id(i) if i.valor() == 7));
        assert_eq!(id_obligatorio(None), IdObligatorio::Falta);
    }

    #[test]
    fn textos_y_entidades() {
        let a = leer(r#"{"t":"x","n":null,"m":5,"entities":["a",3,null,true]}"#).unwrap();
        assert_eq!(texto_opcional(&a, "t"), Ok(Some("x".into())));
        assert_eq!(texto_opcional(&a, "n"), Ok(None));
        assert_eq!(texto_opcional(&a, "falta"), Ok(None));
        assert_eq!(
            texto_opcional(&a, "m"),
            Err("el parámetro `m` debe ser texto.".into())
        );
        // `null` se salta (`if (raw == null) continue` del grafo de Node); el resto, `String(x)`.
        assert_eq!(
            entidades(&a),
            Some(vec!["a".into(), "3".into(), "true".into()])
        );
        assert!(numero_o_nan(a.campo("t")).is_nan());
    }
}
