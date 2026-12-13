//! Vista del genoma para los hooks: los reflejos con evento y tap.
//!
//! Por qué es una vista y no otro lector: el genoma es una única fuente de datos común a Node y
//! a Rust (`MIGRACION.md` §3) y su carga vive en [`crate::adn`] (validación idéntica a
//! `src/adn.js`). Aquí solo se proyecta la parte que consumen los hooks; duplicar el lector
//! sería justo el drift que esa decisión evita.
//!
//! Puerta pública: [`Genoma`], [`Reflejo`], [`ruta_genoma`].

use crate::adn::{ruta_adn, Adn};
use crate::error::ErrorHook;
use std::path::{Path, PathBuf};

/// Un reflejo del genoma que se re-dispara en un evento de hook mediante un tap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reflejo {
    /// Identificador (`adn-NNN`); entra en la clave del cerrojo.
    pub id: String,
    /// Evento de hook al que se asocia (`PreToolUse`, `PostToolUse`...).
    pub evento: String,
    /// Patrón de herramienta; `*` si el dato no trae uno.
    pub matcher: String,
    /// Texto breve que se inyecta.
    pub tap: String,
}

/// Parte del genoma que usan los hooks, en el orden del fichero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Genoma {
    /// Versión del genoma.
    pub version: String,
    /// Reflejos con `event` y `tap` no vacíos, en el orden de `reflejos`.
    pub reflejos: Vec<Reflejo>,
}

/// Ubicación del fichero de datos bajo la raíz de instalación.
pub fn ruta_genoma(raiz: &Path) -> PathBuf {
    ruta_adn(raiz)
}

impl Genoma {
    /// Lee y valida el fichero de datos.
    ///
    /// Valida lo mismo que el cargador de Node (`version` cadena, `referencia` y
    /// `reflejos` listas) y falla alto y temprano: un genoma ausente o corrupto dejaría
    /// al agente sin reflejos en silencio.
    ///
    /// # Errors
    ///
    /// [`ErrorHook::Genoma`] si falta, no es JSON válido o le faltan claves.
    pub fn cargar(ruta: &Path) -> Result<Self, ErrorHook> {
        let adn = Adn::cargar(ruta).map_err(|e| ErrorHook::Genoma {
            ruta: e.ruta,
            detalle: e.detalle,
        })?;
        let reflejos = adn
            .reflejos
            .iter()
            .filter_map(|s| {
                Some(Reflejo {
                    id: s.id.clone(),
                    evento: s.event.clone()?,
                    matcher: s.matcher.clone().unwrap_or_else(|| "*".to_string()),
                    tap: s.tap.clone()?,
                })
            })
            .collect();
        Ok(Self {
            version: adn.version,
            reflejos,
        })
    }

    /// Reflejos de un evento, en el orden del fichero.
    pub fn de_evento<'a>(&'a self, evento: &'a str) -> impl Iterator<Item = &'a Reflejo> {
        self.reflejos.iter().filter(move |r| r.evento == evento)
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn extrae_los_taps_del_genoma_real() {
        let raiz = crate::rutas::Rutas::detectar().unwrap();
        let g = Genoma::cargar(&ruta_genoma(raiz.raiz())).unwrap();
        let ids = |ev: &str| {
            g.de_evento(ev)
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>()
                .join(",")
        };
        assert_eq!(ids("PreToolUse"), "adn-022,adn-035");
        assert_eq!(ids("PostToolUse"), "adn-030,adn-032");
        assert_eq!(ids("PostToolUseFailure"), "adn-036");
        let f = g.de_evento("PostToolUseFailure").next().unwrap();
        assert_eq!(f.matcher, "*");
    }

    #[test]
    fn rechaza_formas_invalidas() {
        let d = std::env::temp_dir().join(format!("engram-genoma-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("adn.json");
        for malo in [
            "",
            "{",
            "[]",
            r#"{"version":1,"referencia":[],"reflejos":[]}"#,
        ] {
            std::fs::write(&f, malo).unwrap();
            assert!(
                matches!(Genoma::cargar(&f), Err(ErrorHook::Genoma { .. })),
                "{malo}"
            );
        }
        std::fs::write(&f, r#"{"version":"1","referencia":[],"reflejos":[{"id":"a","trigger":"x","lesson":"y","event":"E","tap":"t"},{"id":"b","trigger":"x","lesson":"y","tap":"t"}]}"#).unwrap();
        let g = Genoma::cargar(&f).unwrap();
        assert_eq!(g.reflejos.len(), 1);
        assert_eq!(g.reflejos[0].matcher, "*");
        let _ = std::fs::remove_dir_all(&d);
    }
}
