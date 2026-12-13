//! Clave de casado: la fuente única de «normalizar para casar» (porte de `normalizeText` y
//! `normalizeMatchKey` de `src/topic-boost.js` y de `normalizeScopeKey` de
//! `src/project-scope.js`).
//!
//! Por qué una sola clave: lo almacenado conserva la forma que escribió el humano y solo la
//! COMPARACIÓN colapsa las variantes de caja, diacríticos y espacios. Si el ámbito de un handoff
//! se guarda como «SUGO-IA» y se consulta como «sugo-ia», casar por cadena literal los convertía
//! en dos proyectos distintos y el handoff parecía no existir (caso 27/07/2026). Antipatrón que
//! evita: filtrar por literal un identificador que el humano teclea.
//!
//! Puerta pública: [`normalizar_texto`], [`clave_de_casado`], [`clave_de_ambito`].

use crate::compat_js::{a_minusculas, colapsar_espacios_js, recortar_js, sin_marcas_nfd};

/// Minúsculas y sin diacríticos: `String(text).normalize('NFD').replace(/[̀-ͯ]/g, '')
/// .toLowerCase()`. La `ñ` pierde su tilde (queda `n`), aceptable para casar tokens técnicos.
pub fn normalizar_texto(texto: &str) -> String {
    a_minusculas(&sin_marcas_nfd(texto))
}

/// Clave de casado de un texto corto: [`normalizar_texto`], recorte y colapso de los espacios
/// internos. Cadena vacía si el texto es vacío o solo espacios.
pub fn clave_de_casado(texto: &str) -> String {
    colapsar_espacios_js(recortar_js(&normalizar_texto(texto)))
}

/// Clave de casado de un `project_scope`. `None` («sin proyecto») es una clase de equivalencia
/// propia: solo casa con `None`, nunca con un ámbito concreto ni con la cadena vacía; por eso un
/// ámbito vacío o de solo espacios también colapsa a `None`.
///
/// El `typeof scope !== 'string'` de Node (números, objetos...) lo resuelve aquí el tipo: quien
/// no tenga un texto pasa `None`.
pub fn clave_de_ambito(ambito: Option<&str>) -> Option<String> {
    let clave = clave_de_casado(ambito?);
    (!clave.is_empty()).then_some(clave)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn claves_de_casado() {
        assert_eq!(normalizar_texto("Camión ÑANDÚ"), "camion nandu");
        assert_eq!(clave_de_casado("  SUGO-IA \t  Ñu "), "sugo-ia nu");
        assert_eq!(clave_de_casado(" \u{FEFF} "), "");
    }

    #[test]
    fn clave_de_ambito_distingue_sin_proyecto() {
        assert_eq!(clave_de_ambito(None), None);
        assert_eq!(clave_de_ambito(Some("   ")), None);
        assert_eq!(
            clave_de_ambito(Some("SUGO-IA")),
            Some("sugo-ia".to_string())
        );
    }
}
