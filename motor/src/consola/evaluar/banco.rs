//! El banco de evaluación en disco: de dónde salen el conjunto «golden» (consultas con su verdad
//! terreno), el corpus congelado contra el que se mide y la línea base de cada modo, y cómo se lee
//! el conjunto (porte de `goldenPath`, `evalCorpusPath`, `baselinePath` y la carga de `runEval` de
//! `bin/eval.js`).
//!
//! Los ficheros viven en `<raíz>/tests/fixtures`. El banco v1 es el que se versiona: SINTÉTICO
//! (memorias inventadas en `banco-sintetico.json`, regenerable según `tests/fixtures/LEEME.md`). El
//! banco v2 referencia ids del corpus propio de cada máquina y no se confirma en git.
//!
//! Puerta pública: [`Banco`], [`Caso`], [`ruta_golden`], [`ruta_corpus`], [`es_del_banco`],
//! [`ruta_linea_base`] y [`cargar_casos`].

use std::path::{Path, PathBuf};

use super::modos::Modo;
use crate::json::{leer, Valor};
use crate::lectura_acotada::TOPE_FICHERO_DE_USUARIO;

/// Qué banco se mide (`--golden`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Banco {
    /// El histórico (n=31).
    V1,
    /// El Golden v2 (seis categorías) sobre el snapshot de cada máquina.
    V2,
}

impl Banco {
    /// El banco que nombra `--golden`; `None` si no es `v1` ni `v2`.
    pub fn analizar(texto: &str) -> Option<Banco> {
        match texto {
            "v1" => Some(Banco::V1),
            "v2" => Some(Banco::V2),
            _ => None,
        }
    }

    /// Su nombre en la línea de órdenes y en el informe.
    pub fn nombre(self) -> &'static str {
        match self {
            Banco::V1 => "v1",
            Banco::V2 => "v2",
        }
    }
}

/// Carpeta de los ficheros del banco dentro de la raíz del repositorio.
fn carpeta(raiz: &Path) -> PathBuf {
    raiz.join("tests").join("fixtures")
}

/// Fichero del conjunto golden del banco.
pub fn ruta_golden(raiz: &Path, banco: Banco) -> PathBuf {
    carpeta(raiz).join(match banco {
        Banco::V1 => "golden-set.json",
        Banco::V2 => "golden-set-v2.json",
    })
}

/// Corpus congelado del banco. Desacopla el gate del corpus VIVO, que crece con cualquier cliente
/// y haría derivar los modos sensibles al corpus global; un test anti-regresión corre sobre
/// sustrato fijo.
pub fn ruta_corpus(raiz: &Path, banco: Banco) -> PathBuf {
    carpeta(raiz).join(match banco {
        Banco::V1 => "eval-corpus.db",
        Banco::V2 => "eval-corpus-v2.db",
    })
}

/// ¿`ruta` es un fichero de la carpeta del banco? Esos ficheros están congelados (versionados o
/// generados a propósito con `--snapshot-corpus`) y nadie los sirve: se copian sin abrirlos en
/// sitio, también si llegan por `--db`. Se comparan las carpetas canónicas para que una ruta
/// relativa o con otra forma no se escape; si alguna no se resuelve, no es del banco.
pub fn es_del_banco(raiz: &Path, ruta: &Path) -> bool {
    let canonica = |p: &Path| std::fs::canonicalize(p).ok();
    match (
        ruta.parent().and_then(|p| {
            canonica(if p.as_os_str().is_empty() {
                Path::new(".")
            } else {
                p
            })
        }),
        canonica(&carpeta(raiz)),
    ) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// Línea base de un modo: cada camino de recuperación congela la suya, y los dos bancos no son
/// comparables entre sí (el v2 lleva el sufijo `.v2`).
pub fn ruta_linea_base(raiz: &Path, modo: Modo, banco: Banco) -> PathBuf {
    let fichero = modo.fichero_linea_base();
    let nombre = match banco {
        Banco::V1 => fichero.to_owned(),
        Banco::V2 => fichero.replace(".json", ".v2.json"),
    };
    carpeta(raiz).join(nombre)
}

/// Una consulta del conjunto golden con su verdad terreno.
#[derive(Debug, Clone, PartialEq)]
pub struct Caso {
    /// `id` tal cual figura en el fichero (no siempre hay).
    pub id: Option<Valor>,
    /// `mode`: la familia del caso (canónico, coloquial, negativo...).
    pub modo: Option<Valor>,
    /// Texto de la consulta.
    pub consulta: String,
    /// `category` (`serendipia`, `adversarial`, `multi-hop`, `noise-floor`...).
    pub categoria: Option<String>,
    /// Ids que deben aparecer. Vacío = consulta negativa.
    pub relevantes: Vec<i64>,
    /// Ids que NO deben aparecer (solo en negativas).
    pub prohibidos: Vec<i64>,
    /// `created_before`: caso temporal «as-of» (la verdad es la versión vigente ENTONCES).
    pub creada_hasta: Option<f64>,
    /// `include_superseded === true`.
    pub incluir_supersedidas: bool,
}

/// Lista de ids de `clave` (`c.relevant || []`).
fn ids(caso: &Valor, clave: &str, n: usize) -> Result<Vec<i64>, String> {
    match caso.campo(clave) {
        None | Some(Valor::Nulo) => Ok(Vec::new()),
        Some(Valor::Lista(xs)) => xs
            .iter()
            .map(|x| {
                x.como_numero()
                    .filter(|v| v.fract() == 0.0 && v.abs() < 9.0e15)
                    .map(|v| v as i64)
                    .ok_or_else(|| format!("el caso {n}: `{clave}` solo admite ids enteros"))
            })
            .collect(),
        Some(_) => Err(format!("el caso {n}: `{clave}` debe ser una lista de ids")),
    }
}

/// Lee los casos del conjunto golden en `ruta`. Un conjunto sin `cases` es un banco vacío (como
/// `golden.cases || []` en Node); un fichero ilegible o un caso mal formado es un error, porque
/// medir sobre la mitad de un banco daría una cifra que nadie podría comparar.
///
/// # Errors
/// El mensaje de un fichero que no se lee, que no es JSON o con un caso sin `query` de texto o con
/// ids que no son enteros.
pub fn cargar_casos(ruta: &Path) -> Result<Vec<Caso>, String> {
    let texto = crate::lectura_acotada::leer_texto_estricto(ruta, TOPE_FICHERO_DE_USUARIO)
        .map_err(|e| e.to_string())?;
    let raiz = leer(&texto).map_err(|e| e.to_string())?;
    let Some(Valor::Lista(casos)) = raiz.campo("cases") else {
        return Ok(Vec::new());
    };
    casos
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let n = i + 1;
            let Some(Valor::Texto(consulta)) = c.campo("query") else {
                return Err(format!("el caso {n} no tiene `query` de texto"));
            };
            Ok(Caso {
                id: c.campo("id").cloned(),
                modo: c.campo("mode").cloned(),
                consulta: consulta.clone(),
                categoria: match c.campo("category") {
                    Some(Valor::Texto(t)) => Some(t.clone()),
                    _ => None,
                },
                relevantes: ids(c, "relevant", n)?,
                prohibidos: ids(c, "forbidden", n)?,
                creada_hasta: c
                    .campo("created_before")
                    .and_then(Valor::como_numero)
                    .filter(|v| v.is_finite()),
                incluir_supersedidas: c.campo("include_superseded") == Some(&Valor::Booleano(true)),
            })
        })
        .collect()
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn rutas_del_banco() {
        let raiz = Path::new("r");
        assert!(ruta_golden(raiz, Banco::V2).ends_with("golden-set-v2.json"));
        assert!(ruta_corpus(raiz, Banco::V1).ends_with("eval-corpus.db"));
        assert!(
            ruta_linea_base(raiz, Modo::Hook, Banco::V2).ends_with("golden-baseline.hook.v2.json")
        );
        assert!(ruta_linea_base(raiz, Modo::Pure, Banco::V2).ends_with("golden-baseline.v2.json"));
        assert_eq!(Banco::analizar("v3"), None);
    }
}
