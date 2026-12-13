//! Perfiles de capacidades por cliente (porte de `src/ClientProfiles.js`).
//!
//! Por qué una tabla de datos: cada cliente de IA admite un subconjunto distinto de eventos con
//! inyección (`PUSH`); el resto el agente lo cubre solo desde el arranque (`PULL`). Decidir por
//! perfil, y no con condiciones sueltas por cliente, mantiene un único sitio donde añadir o
//! cambiar un cliente.
//!
//! DÓNDE VIVE LA TABLA: en `recursos/perfiles-cliente.json`, común a Node y a Rust e incrustada
//! al compilar ([`crate::recursos`], D-23). Antes estaba copiada en código en los dos lenguajes
//! y un cliente nuevo habría que darlo de alta dos veces; una copia olvidada deja a un cliente
//! sin taps (o con taps que no puede recibir) sin que nada avise. Un cliente no catalogado recibe
//! el perfil PULL puro.
//!
//! Los datos ilegibles (no ocurre: van incrustados y los valida una prueba) se comportan como «el
//! cliente no puede recibir inyección»: el lado seguro, el hook calla.
//!
//! Puerta pública: [`Capacidad`], [`capacidad`], [`es_push`].

use crate::error::ErrorRecursos;
use crate::json::Valor;
use crate::recursos::{datos, forma, Fichero};
use std::collections::HashMap;
use std::sync::OnceLock;

/// Qué puede hacer un cliente en un evento de hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Capacidad {
    /// El hook puede inyectar contexto al modelo.
    Push,
    /// El agente se autodispara desde el arranque; no hay inyección.
    Pull,
    /// El cliente no tiene ese evento.
    NoAplica,
    /// Solo observa (telemetría), no inyecta.
    Obs,
}

/// Un perfil: capacidad por nombre de evento.
type Perfil = HashMap<String, Capacidad>;

struct Tabla {
    clientes: HashMap<String, Perfil>,
    puro: Perfil,
}

fn capacidad_de(v: &Valor) -> Option<Capacidad> {
    match v.como_texto()? {
        "PUSH" => Some(Capacidad::Push),
        "PULL" => Some(Capacidad::Pull),
        "N/A" => Some(Capacidad::NoAplica),
        "OBS" => Some(Capacidad::Obs),
        _ => None,
    }
}

fn perfil_de(v: &Valor, nombre: &str) -> Result<Perfil, ErrorRecursos> {
    let objeto = v.como_objeto().ok_or_else(|| {
        forma(
            Fichero::PerfilesCliente,
            format!("`{nombre}` no es un objeto"),
        )
    })?;
    objeto
        .iter()
        .map(|(evento, c)| {
            capacidad_de(c)
                .map(|c| (evento.to_string(), c))
                .ok_or_else(|| {
                    forma(
                        Fichero::PerfilesCliente,
                        format!("{nombre}.{evento}: estado desconocido"),
                    )
                })
        })
        .collect()
}

fn tabla() -> Result<&'static Tabla, ErrorRecursos> {
    static T: OnceLock<Result<Tabla, ErrorRecursos>> = OnceLock::new();
    T.get_or_init(|| {
        let d = datos(Fichero::PerfilesCliente)?;
        let perfiles = d
            .campo("perfiles")
            .and_then(Valor::como_objeto)
            .ok_or_else(|| forma(Fichero::PerfilesCliente, "falta el objeto `perfiles`"))?;
        let clientes = perfiles
            .iter()
            .map(|(nombre, v)| perfil_de(v, nombre).map(|p| (nombre.to_string(), p)))
            .collect::<Result<HashMap<_, _>, _>>()?;
        let puro = perfil_de(
            d.campo("puro")
                .ok_or_else(|| forma(Fichero::PerfilesCliente, "falta el perfil `puro`"))?,
            "puro",
        )?;
        Ok(Tabla { clientes, puro })
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Capacidad de `cliente` en `evento`; `None` si el perfil no menciona el evento (o si los datos
/// fueran ilegibles). Un cliente desconocido usa el perfil PULL puro.
pub fn capacidad(cliente: &str, evento: &str) -> Option<Capacidad> {
    let t = tabla().ok()?;
    t.clientes
        .get(cliente)
        .unwrap_or(&t.puro)
        .get(evento)
        .copied()
}

/// ¿Puede el cliente recibir inyección en ese evento? Un evento fuera del perfil no.
pub fn es_push(cliente: &str, evento: &str) -> bool {
    capacidad(cliente, evento) == Some(Capacidad::Push)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn perfiles_conocidos() {
        assert!(es_push("claude-code", "PreToolUse"));
        assert!(!es_push("antigravity", "PreToolUse"));
        assert!(es_push("antigravity", "PostToolUse"));
        assert!(es_push("antigravity", "PostToolUseFailure"));
        assert!(!es_push("desconocido", "PostToolUse"));
        assert!(!es_push("claude-code", "EventoInventado"));
        assert_eq!(capacidad("claude-code", "PreCompact"), Some(Capacidad::Obs));
        assert_eq!(capacidad("cursor", "SessionEnd"), Some(Capacidad::NoAplica));
        assert_eq!(
            capacidad("desconocido", "SessionStart"),
            Some(Capacidad::Pull)
        );
    }
}
