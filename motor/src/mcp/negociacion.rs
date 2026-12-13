//! Negociación de `initialize`: versión de protocolo, capacidades e identidad del servidor.
//!
//! Reproduce al byte lo que contesta el SDK oficial de MCP (v1.30) con la configuración
//! del servidor de Node: si el cliente pide una versión que el servidor conoce se la
//! devuelve; si pide una desconocida (o una futura) el servidor responde con SU última
//! versión y es el cliente quien decide si la acepta, como manda la especificación.
//!
//! Puerta pública: [`VERSIONES_SOPORTADAS`], [`version_negociada`], [`respuesta_inicializar`].

use super::mensaje::objeto;
use crate::json::Valor;

/// Versiones de protocolo que acepta el SDK, de la más nueva a la más antigua. La primera
/// es la que se ofrece ante una versión desconocida.
pub const VERSIONES_SOPORTADAS: [&str; 5] = [
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
    "2024-10-07",
];

/// Nombre con el que se anuncia el servidor (`serverInfo.name`).
const NOMBRE_SERVIDOR: &str = "engram";
/// Versión con la que se anuncia (`serverInfo.version`). Es una constante histórica de
/// Node (`0.1.0`), no la del paquete: se conserva igual para no cambiar lo que ven los clientes.
const VERSION_SERVIDOR: &str = "0.1.0";

/// Versión de protocolo con la que se responde a la pedida por el cliente.
pub fn version_negociada(pedida: &str) -> &'static str {
    VERSIONES_SOPORTADAS
        .iter()
        .find(|v| **v == pedida)
        .copied()
        .unwrap_or(VERSIONES_SOPORTADAS[0])
}

/// Resultado de `initialize`. Capacidades: herramientas con aviso de cambio de lista y
/// prompts. Nada más (ni `logging` ni `resources`), de modo que los demás métodos
/// responden «Method not found».
pub fn respuesta_inicializar(pedida: &str) -> Valor {
    objeto([
        (
            "protocolVersion",
            Valor::Texto(version_negociada(pedida).to_string()),
        ),
        (
            "capabilities",
            objeto([
                ("tools", objeto([("listChanged", Valor::Booleano(true))])),
                ("prompts", objeto([])),
            ]),
        ),
        (
            "serverInfo",
            objeto([
                ("name", Valor::Texto(NOMBRE_SERVIDOR.to_string())),
                ("version", Valor::Texto(VERSION_SERVIDOR.to_string())),
            ]),
        ),
    ])
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::escribir;

    #[test]
    fn cada_version_conocida_se_devuelve_tal_cual() {
        for v in VERSIONES_SOPORTADAS {
            assert_eq!(version_negociada(v), v);
        }
    }

    #[test]
    fn version_desconocida_recibe_la_ultima() {
        assert_eq!(version_negociada("1999-01-01"), "2025-11-25");
        assert_eq!(version_negociada(""), "2025-11-25");
        assert_eq!(version_negociada("2026-06-01"), "2025-11-25");
    }

    #[test]
    fn forma_exacta_de_la_respuesta() {
        assert_eq!(
            escribir(&respuesta_inicializar("2025-03-26")).unwrap(),
            r#"{"protocolVersion":"2025-03-26","capabilities":{"tools":{"listChanged":true},"prompts":{}},"serverInfo":{"name":"engram","version":"0.1.0"}}"#
        );
    }
}
