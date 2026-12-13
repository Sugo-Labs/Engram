//! Lectura estricta de identificadores de Spark dados en la línea de órdenes.
//!
//! Único dueño de la regla «un id de consola es un entero positivo exacto»: `cosecha` y
//! `colmena compartir`/`ocultar` la leían cada una por su cuenta con `parseInt` (laxo: `12x` era
//! 12) y descartaban en silencio lo inválido, de modo que un `--aplicar 12x,13` firmaba sobre un
//! id que el usuario no escribió y un error de tecleo desaparecía sin rastro. Aquí lo inválido es
//! un error de uso que nombra los trozos rechazados: no se actúa sobre ids a medias.

use crate::compat_js::ENTERO_SEGURO_JS;

/// Ids de los valores de una opción o de los posicionales: cada valor puede traer varios
/// separados por comas (`1,2,3`) y los valores sueltos se suman (`1 2 3`).
///
/// Los trozos vacíos (una coma final, `1,,2`) son del separador y no cuentan como id. Un id es
/// solo dígitos ASCII, en `1..=2^53-1` (el mayor entero que el JSON que viaja al demonio
/// representa sin pérdida); `+3`, `-3`, `0`, `1.5` y `12x` se rechazan.
///
/// # Errors
/// El motivo de uso, con TODOS los trozos no válidos (no solo el primero: se corrige de una vez).
pub fn ids_de_argumentos<'a>(
    valores: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<i64>, String> {
    let mut ids = Vec::new();
    let mut invalidos: Vec<String> = Vec::new();
    for valor in valores {
        for trozo in valor.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            match id_exacto(trozo) {
                Some(id) => ids.push(id),
                None => invalidos.push(format!("«{trozo}»")),
            }
        }
    }
    if invalidos.is_empty() {
        Ok(ids)
    } else {
        Err(format!(
            "id no válido ({}): se esperan enteros positivos exactos",
            invalidos.join(", ")
        ))
    }
}

/// El entero positivo exacto de `trozo`, o `None`.
fn id_exacto(trozo: &str) -> Option<i64> {
    if !trozo.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // Más de 18 dígitos no cabe en `i64`: `parse` falla y el id se rechaza igual.
    let n: i64 = trozo.parse().ok()?;
    (n >= 1 && (n as f64) <= ENTERO_SEGURO_JS).then_some(n)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn acepta_listas_con_comas_y_valores_sueltos() {
        assert_eq!(
            ids_de_argumentos(["1,2", " 3 ", "4,"]),
            Ok(vec![1, 2, 3, 4])
        );
        assert_eq!(ids_de_argumentos([]), Ok(Vec::new()));
    }

    #[test]
    fn rechaza_lo_no_exacto_y_nombra_todos_los_trozos() {
        for malo in ["12x", "0", "-3", "+3", "1.5", "abc", "9007199254740992"] {
            assert!(ids_de_argumentos([malo]).is_err(), "{malo}");
        }
        let e = ids_de_argumentos(["1,12x", "0"]).unwrap_err();
        assert!(e.contains("«12x»") && e.contains("«0»"), "{e}");
        assert_eq!(
            ids_de_argumentos(["9007199254740991"]),
            Ok(vec![9_007_199_254_740_991])
        );
    }
}
