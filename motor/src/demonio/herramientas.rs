//! Herramientas MCP que anuncia el demonio (`admin.tools`) y su comprobación de existencia.
//!
//! La lista y los esquemas NO se escriben en el código: son DATO común a Node y a Rust en
//! `recursos/herramientas.json` (decisión D-23; antes eran unas 800 líneas
//! de literales dentro de `createApp`). Se incrustan en el ejecutable y se interpretan una sola
//! vez. `engram_reload` no está en el fichero: Node solo la anuncia con `ENGRAM_HOT_RELOAD` y el
//! demonio de Rust no tiene recarga en caliente, así que nunca la anuncia (aunque
//! `tool.call` con ese nombre siga contestando, igual que en Node con la recarga apagada).
//!
//! Puerta pública: [`lista`], [`existe`].

use crate::error::ErrorRecursos;
use crate::json::Valor;
use crate::recursos::{datos, forma, Fichero};

/// El array de herramientas tal cual está en el fichero (`{name, description, inputSchema,
/// _meta?}` por entrada), listo para servirse como `result.tools`.
///
/// # Errors
///
/// [`ErrorRecursos`] si el fichero incrustado no tiene la forma esperada (una prueba lo descarta en
/// cada compilación, así que en la práctica no ocurre).
pub fn lista() -> Result<&'static [Valor], ErrorRecursos> {
    datos(Fichero::Herramientas)?
        .campo("herramientas")
        .and_then(Valor::como_lista)
        .ok_or_else(|| forma(Fichero::Herramientas, "falta la lista `herramientas`"))
}

/// ¿Está `nombre` entre las herramientas anunciadas? Es la comprobación de `unknown_tool`: se
/// decide ANTES de despachar para dar el código estable (el despacho de Node envolvería una tool
/// desconocida en `isError`, y el contrato exige que el cliente no la confunda con un fallo de
/// la herramienta).
///
/// # Errors
///
/// Los de [`lista`].
pub fn existe(nombre: &str) -> Result<bool, ErrorRecursos> {
    Ok(lista()?
        .iter()
        .any(|t| t.campo("name").and_then(Valor::como_texto) == Some(nombre)))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    // Desde la 5.1.0 son 17: `edit_preference` y `delete_preference` se retiraron (retocar y retirar
    // son operaciones del plan de `set_preference`, spec de las capas, criterio 12).
    fn son_las_diecisiete_incondicionales_con_su_esquema() {
        let l = lista().unwrap();
        assert_eq!(l.len(), 17);
        assert!(!existe("edit_preference").unwrap() && !existe("delete_preference").unwrap());
        for t in l {
            let nombre = t.campo("name").and_then(Valor::como_texto).unwrap();
            assert!(!nombre.is_empty());
            assert!(t.campo("description").and_then(Valor::como_texto).is_some());
            assert!(t.campo("inputSchema").is_some(), "{nombre} sin inputSchema");
        }
        assert!(existe("recall").unwrap());
        assert!(existe("get_adn").unwrap());
        assert!(existe("handoff").unwrap());
        // Condicional a la recarga en caliente de Node: no se anuncia.
        assert!(!existe("engram_reload").unwrap());
        assert!(!existe("no_existe").unwrap());
    }

    #[test]
    fn solo_las_tres_calientes_se_cargan_de_entrada() {
        let calientes: Vec<&str> = lista()
            .unwrap()
            .iter()
            .filter(|t| {
                t.campo("_meta")
                    .and_then(|m| m.campo("anthropic/alwaysLoad"))
                    .and_then(Valor::como_booleano)
                    == Some(true)
            })
            .filter_map(|t| t.campo("name").and_then(Valor::como_texto))
            .collect();
        assert_eq!(calientes, vec!["recall", "remember", "mark_useful"]);
    }
}
