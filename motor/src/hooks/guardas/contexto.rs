//! Contexto de las marcas de un evento de hook y los nombres de las marcas que ponen las guardas.
//!
//! Único dueño de dos cosas: (1) cómo se saca de la entrada del hook QUIÉN es el contexto, y (2)
//! cómo se llaman las marcas. El almacén (`almacen::marcas`) solo guarda texto y no sabe qué
//! significa.
//!
//! Contexto = (`session_id`, `agent_id` o principal). Dato de la fase 0 (entradas reales de Claude
//! Code): un peón comparte `session_id` con la sesión principal y solo `agent_id` los distingue, así
//! que sin él un peón heredaría las capas del principal y al revés. El «turno» es `prompt_id`, que
//! es el mismo en todos los eventos de un turno, peones incluidos.
//!
//! Puerta pública: [`contexto_de`], [`turno_de`], [`marca_de_capa`], [`MARCA_TURNO`].

use super::herramientas::Malformada;
use crate::almacen::capas::NombreDeCapa;
use crate::almacen::marcas::{Agente, ContextoDeMarcas, IdDePeon, VALOR_MAX};
use crate::json::Valor;

/// Marca con el turno (`prompt_id`) en que el contexto propuso su último plan de preferencias.
pub const MARCA_TURNO: &str = "turno_propuesta";

/// Prefijo de la marca «capa cargada»; detrás va el nombre de la capa.
const PREFIJO_CAPA: &str = "capa:";

/// Nombre de la marca «esta capa está cargada en este contexto».
pub fn marca_de_capa(capa: &NombreDeCapa) -> String {
    format!("{PREFIJO_CAPA}{}", capa.como_texto())
}

/// Contexto de marcas de la entrada de un hook.
///
/// # Errors
///
/// [`Malformada::Contexto`] si falta `session_id` o no es texto, o si `agent_id` existe pero no es
/// un identificador válido. Un `agent_id` ausente o `null` es la sesión principal.
pub fn contexto_de(entrada: &Valor) -> Result<ContextoDeMarcas, Malformada> {
    let sesion = entrada
        .campo("session_id")
        .and_then(Valor::como_texto)
        .ok_or(Malformada::Contexto("session_id"))?;
    let agente = match entrada.campo("agent_id") {
        None | Some(Valor::Nulo) => Agente::Principal,
        Some(v) => {
            let id = v.como_texto().ok_or(Malformada::Contexto("agent_id"))?;
            Agente::Peon(IdDePeon::nuevo(id).map_err(|_| Malformada::Contexto("agent_id"))?)
        }
    };
    ContextoDeMarcas::nuevo(sesion, agente).map_err(|_| Malformada::Contexto("session_id"))
}

/// Turno de la entrada (`prompt_id`).
///
/// # Errors
///
/// [`Malformada::Contexto`] si falta, no es texto, está vacío o no cabe en el valor de una marca.
pub fn turno_de(entrada: &Valor) -> Result<&str, Malformada> {
    entrada
        .campo("prompt_id")
        .and_then(Valor::como_texto)
        .filter(|t| !t.is_empty() && t.chars().count() <= VALOR_MAX)
        .ok_or(Malformada::Contexto("prompt_id"))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    #[test]
    fn principal_y_peon_son_contextos_distintos_con_la_misma_sesion() {
        let principal = leer(r#"{"session_id":"s"}"#).unwrap();
        let peon = leer(r#"{"session_id":"s","agent_id":"a1"}"#).unwrap();
        assert_ne!(contexto_de(&principal), contexto_de(&peon));
        assert_eq!(
            contexto_de(&leer(r#"{"session_id":"s","agent_id":null}"#).unwrap()),
            contexto_de(&principal)
        );
    }

    #[test]
    fn un_contexto_inservible_es_malformado() {
        for t in [
            r#"{}"#,
            r#"{"session_id":7}"#,
            r#"{"session_id":""}"#,
            r#"{"session_id":"s","agent_id":3}"#,
            r#"{"session_id":"s","agent_id":""}"#,
            r#"{"session_id":"s","agent_id":"principal"}"#,
        ] {
            assert!(contexto_de(&leer(t).unwrap()).is_err(), "{t}");
        }
    }

    #[test]
    fn el_turno_es_el_prompt_id() {
        assert_eq!(turno_de(&leer(r#"{"prompt_id":"p1"}"#).unwrap()), Ok("p1"));
        assert!(turno_de(&leer(r#"{}"#).unwrap()).is_err());
        assert!(turno_de(&leer(r#"{"prompt_id":""}"#).unwrap()).is_err());
        assert!(turno_de(&leer(r#"{"prompt_id":5}"#).unwrap()).is_err());
    }

    #[test]
    fn la_marca_de_capa_lleva_el_nombre() {
        let rust = NombreDeCapa::nuevo("rust").unwrap();
        assert_eq!(marca_de_capa(&rust), "capa:rust");
    }
}
