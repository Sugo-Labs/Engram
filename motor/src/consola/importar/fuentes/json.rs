//! Memorias en JSON (`collectFromJson` de `bin/import.js`): un array de objetos
//! `{trigger, lesson, evidence?, topic?, sector?, importance?, volatility?}`, el formato semilla
//! de siempre. Cada elemento se conserva ENTERO (las claves extra salen en el informe `--json`) y
//! recibe `_source_name: "entry-<índice>"`.

use std::path::Path;

use super::ErrorFuente;
use crate::json::{leer, Objeto, Valor};

/// El objeto que sale de `{...elemento}` de JavaScript: un objeto se copia, una lista o un texto
/// dan una clave por posición y el resto (número, booleano, `null`) un objeto vacío.
fn extender(elemento: &Valor) -> Objeto {
    match elemento {
        Valor::Objeto(o) => o.clone(),
        Valor::Lista(l) => {
            let mut o = Objeto::new();
            for (i, v) in l.iter().enumerate() {
                o.insertar(i.to_string(), v.clone());
            }
            o
        }
        Valor::Texto(t) => {
            let mut o = Objeto::new();
            for (i, u) in t.encode_utf16().enumerate() {
                o.insertar(i.to_string(), Valor::Texto(String::from_utf16_lossy(&[u])));
            }
            o
        }
        Valor::Numero(_) | Valor::Booleano(_) | Valor::Nulo => Objeto::new(),
    }
}

/// Lee el fichero. Un JSON que no se lee o que no es un array es un error de uso (código 2).
pub(super) fn de_fichero(ruta: &Path) -> Result<Vec<Objeto>, ErrorFuente> {
    let bytes = super::leer_fuente(ruta, ErrorFuente::uso, "error parseando JSON: ")?;
    let crudo = String::from_utf8_lossy(&bytes);
    let valor = leer(&crudo).map_err(|e| ErrorFuente::uso(format!("error parseando JSON: {e}")))?;
    let Valor::Lista(lista) = valor else {
        return Err(ErrorFuente::uso(
            "error parseando JSON: el JSON debe ser un array".to_owned(),
        ));
    };
    super::comprobar_cantidad(lista.len())?;
    Ok(lista
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let mut o = extender(e);
            o.insertar("_source_name", Valor::Texto(format!("entry-{i}")));
            o
        })
        .collect())
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn extender_como_la_propagacion_de_javascript() {
        let lista = leer(r#"["a","b"]"#).unwrap();
        assert_eq!(extender(&lista).len(), 2);
        assert!(extender(&Valor::Nulo).is_empty());
        assert!(extender(&Valor::Numero(3.0)).is_empty());
        let texto = extender(&Valor::Texto("ab".into()));
        assert_eq!(texto.obtener("1"), Some(&Valor::Texto("b".into())));
    }
}
