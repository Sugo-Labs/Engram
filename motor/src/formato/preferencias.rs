//! Render Markdown de las preferencias del usuario (porte de
//! `src/formatters/PreferencesFormatter.js`).
//!
//! FUENTE ÚNICA del render de preferencias: lo comparten la herramienta MCP `get_preferences`
//! (PULL) y el espejo de fichero que importa el cliente (PUSH). Si el render viviera duplicado en
//! ambos, un cambio de formato haría divergir lo que el agente ve por cada canal.
//!
//! Puerta pública: [`Preferencia`] (y su lista, [`Preferencia::activas`]),
//! [`render_preferencias_markdown`].
use crate::almacen::memorias::listar_por_tipo;
use crate::almacen::{IdMemoria, Lectura};
use crate::error::ErrorAlmacen;

/// Una preferencia activa.
#[derive(Debug, Clone, PartialEq)]
pub struct Preferencia {
    /// Id en el corpus (compacto, `#NN`, por si el usuario quiere auditar o borrar).
    pub id: IdMemoria,
    /// Situación que la dispara.
    pub trigger: String,
    /// Regla.
    pub leccion: String,
}

impl Preferencia {
    /// Las preferencias activas, recientes primero (`Preferences.list`). Una sola lectura para
    /// todos sus consumidores (las herramientas de preferencias, el espejo y `health`, que compara
    /// el espejo con este mismo render): con dos, el diagnóstico daría por desfasado un espejo
    /// sano en cuanto una de las dos cambiara el orden.
    ///
    /// # Errors
    /// El de la lectura del almacén.
    pub fn activas(l: &Lectura<'_>) -> Result<Vec<Preferencia>, ErrorAlmacen> {
        Ok(listar_por_tipo(l, "preference")?
            .into_iter()
            .map(|m| Preferencia {
                id: m.id,
                trigger: m.trigger,
                leccion: m.lesson,
            })
            .collect())
    }
}

/// Markdown limpio de las preferencias (no JSON: el JSON crudo con ids y comillas escapadas era
/// paja que, en PULL, se arrastraba toda la sesión). Misma forma trigger y lección que el hook
/// histórico.
pub fn render_preferencias_markdown(preferencias: &[Preferencia]) -> String {
    if preferencias.is_empty() {
        return "**🎯 Preferencias del usuario**\n\n(no hay preferencias guardadas)".to_string();
    }
    let mut lineas = vec![
        format!("**🎯 Preferencias del usuario ({})**", preferencias.len()),
        String::new(),
    ];
    for p in preferencias {
        lineas.push(format!("**#{} · {}**", p.id, p.trigger));
        lineas.push(p.leccion.clone());
        lineas.push(String::new());
    }
    lineas.join("\n")
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::id::idm;

    #[test]
    fn vacio_y_con_preferencias() {
        assert_eq!(
            render_preferencias_markdown(&[]),
            "**🎯 Preferencias del usuario**\n\n(no hay preferencias guardadas)"
        );
        let p = Preferencia {
            id: idm(7),
            trigger: "t".into(),
            leccion: "l".into(),
        };
        assert_eq!(
            render_preferencias_markdown(&[p]),
            "**🎯 Preferencias del usuario (1)**\n\n**#7 · t**\nl\n"
        );
    }
}
