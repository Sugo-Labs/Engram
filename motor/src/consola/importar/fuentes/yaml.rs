//! El YAML mínimo del frontmatter de las memorias en markdown (`parseSimpleYaml` de
//! `bin/import.js`). Soporta `clave: valor` y UN nivel de anidado; NO soporta listas, multilínea,
//! tipos que no sean texto ni anclas. Es suficiente para el frontmatter que se usa y se porta tal
//! cual (incluidas sus rarezas) porque la paridad con Node se mide contra él.

use crate::compat_js::{es_espacio_js, recortar_js};

/// Un valor del frontmatter: texto o un mapa de un nivel (la clave sin valor abre uno vacío).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValorYaml {
    Texto(String),
    Mapa(Vec<(String, String)>),
}

impl ValorYaml {
    /// Veracidad de JavaScript: un texto vacío no la tiene, un mapa (aunque vacío) sí.
    pub fn es_verdadero(&self) -> bool {
        match self {
            ValorYaml::Texto(t) => !t.is_empty(),
            ValorYaml::Mapa(_) => true,
        }
    }
}

/// El frontmatter ya leído, en el orden en que se escribió (la última clave repetida gana).
#[derive(Debug, Default)]
pub struct Frontmatter(Vec<(String, ValorYaml)>);

impl Frontmatter {
    /// El valor de `clave`.
    pub fn obtener(&self, clave: &str) -> Option<&ValorYaml> {
        self.0.iter().find(|(k, _)| k == clave).map(|(_, v)| v)
    }

    fn poner(&mut self, clave: &str, valor: ValorYaml) {
        match self.0.iter_mut().find(|(k, _)| k == clave) {
            Some(e) => e.1 = valor,
            None => self.0.push((clave.to_owned(), valor)),
        }
    }
}

/// `^([A-Za-z_][A-Za-z0-9_-]*)\s*:\s*(.*)$` sobre una línea ya recortada. `.` de JavaScript no
/// casa con `\r`, `\u2028` ni `\u2029`: una línea que los lleve en el valor no es una clave.
fn clave_y_valor(linea: &str) -> Option<(&str, &str)> {
    let mut chars = linea.char_indices();
    let (_, primera) = chars.next()?;
    if !(primera.is_ascii_alphabetic() || primera == '_') {
        return None;
    }
    let fin = chars
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '_' || *c == '-'))
        .map_or(linea.len(), |(i, _)| i);
    let (clave, resto) = linea.split_at(fin);
    let resto = resto.trim_start_matches(es_espacio_js);
    let valor = resto.strip_prefix(':')?.trim_start_matches(es_espacio_js);
    if valor
        .chars()
        .any(|c| matches!(c, '\r' | '\u{2028}' | '\u{2029}'))
    {
        return None;
    }
    Some((clave, valor))
}

/// `val.replace(/^["']|["']$/g, '').trim()`: quita UNA comilla inicial y UNA final.
fn sin_comillas(valor: &str) -> &str {
    let es_comilla = |c: char| c == '"' || c == '\'';
    let sin_inicio = valor.strip_prefix(es_comilla).unwrap_or(valor);
    // Si la comilla inicial ya se llevó el único carácter, no queda final que quitar.
    let sin_fin = if sin_inicio.len() == valor.len() && valor.is_empty() {
        sin_inicio
    } else {
        sin_inicio.strip_suffix(es_comilla).unwrap_or(sin_inicio)
    };
    recortar_js(sin_fin)
}

/// Lee el frontmatter. Las líneas vacías, los comentarios y lo que no es `clave: valor` se
/// ignoran; una clave sin valor a sangría 0 abre un mapa al que cuelgan las hijas con valor.
pub fn leer(fuente: &str) -> Frontmatter {
    let mut fm = Frontmatter::default();
    let mut padre: Option<String> = None;
    for linea in fuente.split('\n') {
        let linea = linea.strip_suffix('\r').unwrap_or(linea);
        let recortada = recortar_js(linea);
        if recortada.is_empty() || recortada.starts_with('#') {
            continue;
        }
        let sangria = linea.chars().take_while(|c| es_espacio_js(*c)).count();
        let Some((clave, valor)) = clave_y_valor(recortada) else {
            continue;
        };
        let limpio = sin_comillas(valor);
        if sangria == 0 {
            if limpio.is_empty() {
                fm.poner(clave, ValorYaml::Mapa(Vec::new()));
                padre = Some(clave.to_owned());
            } else {
                fm.poner(clave, ValorYaml::Texto(limpio.to_owned()));
                padre = None;
            }
        } else if let (Some(p), false) = (&padre, limpio.is_empty()) {
            // Solo cuelga si el padre sigue siendo un mapa (una clave repetida pudo volverlo texto).
            if let Some((_, ValorYaml::Mapa(hijas))) = fm.0.iter_mut().find(|(k, _)| k == p) {
                match hijas.iter_mut().find(|(k, _)| k == clave) {
                    Some(h) => h.1 = limpio.to_owned(),
                    None => hijas.push((clave.to_owned(), limpio.to_owned())),
                }
            }
        }
    }
    fm
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn texto(fm: &Frontmatter, k: &str) -> Option<String> {
        match fm.obtener(k) {
            Some(ValorYaml::Texto(t)) => Some(t.clone()),
            _ => None,
        }
    }

    #[test]
    fn claves_comillas_y_anidado() {
        let fm = leer("name: uno\ndescription: \"con comillas\"\nmetadata:\n  type: nota\n# nada\n\notra: 'x'\n");
        assert_eq!(texto(&fm, "name").as_deref(), Some("uno"));
        assert_eq!(texto(&fm, "description").as_deref(), Some("con comillas"));
        assert_eq!(texto(&fm, "otra").as_deref(), Some("x"));
        assert_eq!(
            fm.obtener("metadata"),
            Some(&ValorYaml::Mapa(vec![("type".into(), "nota".into())]))
        );
    }

    #[test]
    fn rarezas_de_node() {
        // Una clave sin valor es un mapa (verdadero): quien lo use como texto fallará como en Node.
        assert!(leer("description:\n")
            .obtener("description")
            .unwrap()
            .es_verdadero());
        // Una sola comilla se queda en vacío y la clave abre un mapa.
        assert_eq!(
            leer("a: \"\n").obtener("a"),
            Some(&ValorYaml::Mapa(Vec::new()))
        );
        // Con CRLF y sangría de tabulador.
        let fm = leer("p:\r\n\tk: v\r\n");
        assert_eq!(
            fm.obtener("p"),
            Some(&ValorYaml::Mapa(vec![("k".into(), "v".into())]))
        );
        // La última clave repetida gana, y un texto posterior le quita el mapa a las hijas.
        let fm = leer("a: 1\na: 2\n");
        assert_eq!(texto(&fm, "a").as_deref(), Some("2"));
        let fm = leer("a:\na: texto\n  h: x\n");
        assert_eq!(texto(&fm, "a").as_deref(), Some("texto"));
        // Línea que no es clave.
        assert!(leer("- lista\n1clave: x\n").obtener("1clave").is_none());
        // El punto de JavaScript no casa con U+2028.
        assert!(leer("a: x\u{2028}y\n").obtener("a").is_none());
    }
}
