//! El aviso de arranque de versión nueva: único dueño de la decisión «¿hay que avisar?» y del
//! texto. Función pura sobre la caché ya leída ([`super::cache`]) y la versión instalada; nada de
//! red, de disco ni de reloj, así que el hook de arranque puede llamarla sin coste.
//!
//! Regla: se avisa solo si la última versión conocida es ESTRICTAMENTE mayor que la instalada, con
//! el comparador único [`Version`] (nunca se comparan textos). La frescura de la caché no cuenta:
//! es mejor avisar con el dato de ayer que callar (solo gobierna cuándo se vuelve a consultar). Un
//! `error` anotado no calla un `latest` previo: la caché conserva la última versión conocida
//! precisamente para eso (corrección de R-1, D-450). Frente a Node, que callaba con cualquier
//! error, es la única diferencia de decisión; el texto cambia la orden (`engram actualizar` en
//! lugar de `npm run upgrade`, D-452).
//!
//! Puerta pública: [`aviso_de_version`].

use super::cache::Comprobacion;
use super::version::Version;

/// El bloque que se inyecta en el arranque, o `None` si no hay nada que anunciar.
///
/// El texto va dirigido al AGENTE (el contexto del hook lo ve el modelo, no el usuario), por eso
/// manda avisar al usuario y no actualizar por su cuenta. Conserva la estructura del de Node.
pub fn aviso_de_version(cache: Option<&Comprobacion>, actual: Version) -> Option<String> {
    let ultima = cache?.ultima.filter(|u| *u > actual)?;
    Some(
        [
            "## 🧠📦 SUGO Engram — actualización disponible".to_string(),
            String::new(),
            format!("Hay una versión nueva: **v{ultima}** (instalada: v{actual})."),
            "AVISA al usuario al comienzo de tu primera respuesta: puede actualizar con".to_string(),
            "`engram actualizar` (descarga la release, comprueba su firma y su huella y conserva el ejecutable anterior para volver atrás)".to_string(),
            "y debe reiniciar el cliente MCP al terminar. No actualices tú sin que lo pida.".to_string(),
        ]
        .join("\n"),
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn cache(ultima: Option<&str>, error: Option<&str>) -> Comprobacion {
        Comprobacion {
            comprobada_ms: 1.0,
            actual: None,
            ultima: ultima.map(|t| Version::leer(t).unwrap()),
            error: error.map(str::to_string),
        }
    }

    fn actual(t: &str) -> Version {
        Version::leer(t).unwrap()
    }

    #[test]
    fn avisa_solo_si_la_conocida_es_mayor() {
        let c = cache(Some("v4.23.0"), None);
        let texto = aviso_de_version(Some(&c), actual("4.22.1")).unwrap();
        assert!(
            texto.contains("**v4.23.0** (instalada: v4.22.1)"),
            "{texto}"
        );
        assert!(texto.contains("`engram actualizar`"));
        assert!(!texto.contains("npm"));
        assert!(aviso_de_version(Some(&c), actual("4.23.0")).is_none());
        assert!(aviso_de_version(Some(&c), actual("4.24.0")).is_none());
        // 1.10.0 > 1.9.0: se comparan números, no textos.
        let c = cache(Some("1.10.0"), None);
        assert!(aviso_de_version(Some(&c), actual("1.9.0")).is_some());
    }

    #[test]
    fn sin_cache_o_sin_ultima_no_avisa() {
        assert!(aviso_de_version(None, actual("1.0.0")).is_none());
        assert!(aviso_de_version(Some(&cache(None, None)), actual("1.0.0")).is_none());
        assert!(aviso_de_version(Some(&cache(None, Some("sin red"))), actual("1.0.0")).is_none());
    }

    #[test]
    fn un_error_no_calla_la_ultima_conocida() {
        let c = cache(Some("2.0.0"), Some("sin red"));
        assert!(aviso_de_version(Some(&c), actual("1.0.0")).is_some());
    }
}
