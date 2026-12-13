//! Avisos de arranque: la parte pura del traspaso de marca (porte de `buildRebrandNotice` de
//! `src/notices.js`).
//!
//! El resto de `notices.js` (la lista de avisos, que lee ficheros, el estado de telemetría y la
//! base de datos) llega con el almacén y el ciclo de vida; aquí solo está lo que decide a partir
//! de dos documentos ya leídos, sin tocar disco.
//!
//! Puerta pública: [`aviso_de_traspaso`].

use crate::compat_js::es_verdadero_js;
use crate::json::Valor;

/// Entrada `clave` del objeto `mcpServers` de una configuración MCP, si es «verdadera» en JS
/// (`mcp.mcpServers[clave]`: un objeto o un texto no vacío cuentan; `null`, `false`, `0` y `""`
/// no).
fn servidor<'a>(config: &'a Valor, clave: &str) -> Option<&'a Valor> {
    config
        .campo("mcpServers")
        .filter(|s| es_verdadero_js(s))
        .and_then(|s| s.campo(clave))
        .filter(|v| es_verdadero_js(v))
}

/// Aviso del traspaso de marca: la instalación aún registra la clave MCP vieja del proyecto.
///
/// `mcp` es el `.mcp.json` del proyecto ya interpretado y `usuario_mcp` el `~/.claude.json` del
/// usuario. Se calla (`None`) si no hay clave vieja o si `engram` ya está registrado en CUALQUIER
/// ámbito: la migración pudo registrarlo a nivel de usuario (el ámbito correcto para un servidor
/// central) dejando un residuo en el proyecto, y avisar entonces sería un falso positivo que
/// regañaría para siempre aunque no hubiera nada que migrar.
pub fn aviso_de_traspaso(mcp: Option<&Valor>, usuario_mcp: Option<&Valor>) -> Option<String> {
    let mcp = mcp.filter(|m| es_verdadero_js(m))?;
    servidor(mcp, "miura-recall")?;
    if servidor(mcp, "engram").is_some()
        || usuario_mcp.is_some_and(|u| servidor(u, "engram").is_some())
    {
        return None;
    }
    Some(
        "## 🧠🔁 Miura Recall ahora es SUGO Engram (SLE)\n\n\
         Tu instalación aún registra la clave MCP vieja. Migra con `engram instalar --apply` \
         y reinicia el cliente: la clave pasa a `engram` y las tools a \
         `mcp__engram__*` (revisa tu `permissions.allow`). Tu `.env` antiguo sigue funcionando \
         (dual-read). AVISA al usuario."
            .to_string(),
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::json::leer;

    fn v(texto: &str) -> Valor {
        leer(texto).unwrap_or(Valor::Nulo)
    }

    #[test]
    fn avisa_solo_con_clave_vieja_y_sin_engram() {
        let viejo = v(r#"{"mcpServers":{"miura-recall":{}}}"#);
        assert!(aviso_de_traspaso(Some(&viejo), None).is_some());
        let migrado = v(r#"{"mcpServers":{"miura-recall":{},"engram":{}}}"#);
        assert!(aviso_de_traspaso(Some(&migrado), None).is_none());
        let usuario = v(r#"{"mcpServers":{"engram":{}}}"#);
        assert!(aviso_de_traspaso(Some(&viejo), Some(&usuario)).is_none());
        assert!(aviso_de_traspaso(None, None).is_none());
        assert!(aviso_de_traspaso(Some(&v("{}")), None).is_none());
    }
}
