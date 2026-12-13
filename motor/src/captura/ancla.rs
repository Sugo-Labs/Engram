//! Ancla seguible de una captura (`extractAnchor` de `src/indexer.js`, A6).
//!
//! Por qué existe: la experiencia destilada vale más con una fuente que se pueda volver a abrir
//! (patrón «lección + ancla»; el reflejo de tirar del ancla la usa cuando la lección no basta).
//! Se ficha en su columna para medir qué parte de las capturas va anclada.
//!
//! - Una URL `http(s)` bien formada se acepta tal cual, sin red (validarla en línea violaría la
//!   latencia de `remember`).
//! - Una ruta de fichero (Windows o POSIX, con extensión) solo si EXISTE al capturar: verdad local
//!   del momento. Quien comprueba la existencia lo decide el llamador (`existe`), porque una ruta
//!   relativa se resuelve contra la carpeta de trabajo del proceso, que esta función no lee.
//!
//! Sin ancla no es un error: no todo `evidence` cita una fuente.
//!
//! Puerta pública: [`extraer_ancla`].

use crate::compat_js::longitud_utf16;
use crate::regex::Regex;
use std::sync::OnceLock;

fn url() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, r#"\bhttps?:\/\/[^\s"'<>)\]]+"#, "")
}

/// Puntuación final que no forma parte de la URL (`replace(/[.,;:]+$/, '')`).
fn cola_de_url() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, r"[.,;:]+$", "")
}

/// Rutas con extensión: `C:\...\x.js`, `src/db.js`, `./a/b.md#ancla`, `db.js:123`.
fn ruta() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(
        &R,
        r"(?:[A-Za-z]:[\\/]|\.{0,2}[\\/])?(?:[\w.\-+@ ()]+[\\/])*[\w.\-+@()]+\.\w{1,8}(?:[#:][\w\-.:]+)?",
        "g",
    )
}

/// El fragmento (`#ancla`, `:línea`) no forma parte del fichero en disco.
fn fragmento() -> Option<&'static Regex> {
    static R: OnceLock<Option<Regex>> = OnceLock::new();
    Regex::constante(&R, r"[#:][\w\-.:]*$", "")
}

/// Primera fuente resoluble de `evidence`, o `None`. `existe` responde si una ruta (tal cual
/// aparece, sin el fragmento) es un fichero o carpeta presente.
///
/// Una expresión que no compila o que agota su presupuesto de pasos cuenta como «no casa», igual
/// que el resto de usos constantes del motor de expresiones (sus pruebas descartan lo primero).
pub fn extraer_ancla(evidence: Option<&str>, existe: &dyn Fn(&str) -> bool) -> Option<String> {
    let texto = evidence.unwrap_or("");
    if texto.is_empty() {
        return None;
    }
    if let (Some(re), Some(cola)) = (url(), cola_de_url()) {
        if let Ok(Some(m)) = re.buscar(texto) {
            return cola.reemplazar(m.texto(), "").ok();
        }
    }
    let (re, frag) = (ruta()?, fragmento()?);
    for m in re.todas(texto).ok()? {
        let crudo = m.texto();
        let Ok(en_disco) = frag.reemplazar(crudo, "") else {
            continue;
        };
        // Descarta restos tipo «v1.2» (`fsPath.length < 4`, en unidades UTF-16).
        if longitud_utf16(&en_disco) < 4 {
            continue;
        }
        if existe(&en_disco) {
            return Some(crudo.to_string());
        }
    }
    None
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn url_sin_puntuacion_final_y_rutas_que_existen() {
        let nada = |_: &str| false;
        assert_eq!(
            extraer_ancla(Some("ver https://ejemplo.org/a?b=1. y más"), &nada).as_deref(),
            Some("https://ejemplo.org/a?b=1")
        );
        assert_eq!(extraer_ancla(Some("src/db.js:12"), &nada), None);
        let solo_db = |r: &str| r == "src/db.js";
        assert_eq!(
            extraer_ancla(Some("src/db.js:12 y v1.2"), &solo_db).as_deref(),
            Some("src/db.js:12")
        );
        // Menos de 4 unidades no es una ruta («x.y»); «v1.2» sí se comprueba, como en Node.
        assert_eq!(extraer_ancla(Some("x.y"), &|_: &str| true), None);
        // Los segmentos de carpeta admiten espacios: «caso en src/db.js» es UNA ruta, como en Node.
        assert_eq!(extraer_ancla(Some("caso en src/db.js:12"), &solo_db), None);
        assert_eq!(extraer_ancla(None, &|_: &str| true), None);
    }
}
