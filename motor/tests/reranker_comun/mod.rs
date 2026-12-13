#![expect(
    clippy::panic,
    reason = "código de pruebas: un pánico es el fallo de la prueba"
)]
//! Andamiaje común de las pruebas del reranker (y de su banco de medida): lectura de las
//! referencias generadas con el código real de Node y estadísticos de orden.
//!
//! Variables de entorno de pruebas (si falta alguna, las pruebas FALLAN diciendo qué falta
//! y dónde se espera; saltarse en silencio dejaría la paridad sin verificar). Las máquinas que no
//! pueden tener estos ficheros (la integración continua) renuncian a propósito con
//! `ENGRAM_PRUEBAS_SIN_MODELOS=1`: cada prueba sin su fichero se omite entonces con un aviso por la
//! salida de error (regla y texto: `tests/comun/sin_modelos.rs`):
//! - `ENGRAM_PRUEBAS_GGUF_RERANKER`: ruta de `bge-reranker-v2-m3-Q8_0.gguf`.
//! - `ENGRAM_PRUEBAS_REF_VECTORES`: `referencia.json` (300 textos reales del corpus del
//!   dueño). Datos PERSONALES: no se versionan ni se copian. Ya la usan las pruebas de
//!   embeddings, y aquí sirve para resolver los textos que la referencia real cita por
//!   índice.
//! - `ENGRAM_PRUEBAS_REF_RERANKER_REAL`: `referencia-reranker-real.json`, la salida de
//!   `tests/datos/gen_reranker.mjs` sobre esos textos (ids y puntuaciones; no contiene
//!   texto, solo índices). No se versiona. El generador salió con Node (D-724; sigue en el
//!   historial de git): la referencia ya generada se sigue leyendo, pero no se puede regenerar.
//! - La referencia SINTÉTICA va versionada: `tests/datos/reranker_sintetico.json`.
//!
//! Formato de las dos referencias (el mismo): el de [`leer_referencia`] y `reranker_sintetico.json`. Un
//! «texto» es `{"t": "literal"}` o `{"p": [i, j]}` (textos `i` y `j` de `referencia.json`
//! unidos con un salto de línea).
#![expect(
    clippy::expect_used,
    reason = "código de pruebas: un pánico es el fallo de la prueba (clippy.toml solo exime a las `#[test]`, no a sus ayudantes)"
)]
// `allow` y no `expect`: este módulo lo incluyen varios binarios de pruebas y cada uno usa solo parte
// de sus ayudantes; una expectativa fallaría en los que lo usan todo (dueño único del andamiaje).
#![allow(
    dead_code,
    reason = "andamiaje de pruebas: cada binario usa solo parte de sus ayudantes"
)]

use crate::embeddings_comun::{leer_json, variable, vec_u32, REF_VECTORES};
use engram_motor::json::Valor;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Variable con la ruta del GGUF del reranker.
pub const GGUF_RERANKER: &str = "ENGRAM_PRUEBAS_GGUF_RERANKER";
/// Variable con la ruta de `referencia-reranker-real.json`.
pub const REF_RERANKER_REAL: &str = "ENGRAM_PRUEBAS_REF_RERANKER_REAL";

/// Ruta del GGUF del reranker.
pub fn ruta_gguf_reranker() -> PathBuf {
    let ruta = PathBuf::from(variable(
        GGUF_RERANKER,
        "bge-reranker-v2-m3-Q8_0.gguf (p. ej. data/models/ del repo)",
    ));
    assert!(
        ruta.is_file(),
        "no existe el GGUF de pruebas del reranker {}",
        ruta.display()
    );
    ruta
}

/// Los 300 textos reales de `referencia.json`, leídos UNA vez por proceso (el fichero lleva
/// además un vector de 1024 reales por texto: releerlo por cada texto citado costaría
/// segundos). Se usan para resolver los índices de la referencia real.
pub fn muestra_real() -> &'static [String] {
    static TEXTOS: OnceLock<Vec<String>> = OnceLock::new();
    TEXTOS.get_or_init(|| {
        let r = leer_json(&PathBuf::from(variable(
            REF_VECTORES,
            "referencia.json (300 textos reales)",
        )));
        r.campo("muestra")
            .and_then(Valor::como_lista)
            .expect("referencia sin 'muestra'")
            .iter()
            .map(|m| {
                m.campo("text")
                    .and_then(Valor::como_texto)
                    .expect("texto")
                    .to_string()
            })
            .collect()
    })
}

/// Convierte un «texto» de la referencia (`{"t": ..}` o `{"p": [..]}`) en la cadena real.
/// Los literales no tocan `referencia.json`: la sintética funciona sin ella.
fn resolver(x: &Valor) -> String {
    if let Some(t) = x.campo("t").and_then(Valor::como_texto) {
        return t.to_string();
    }
    let partes = x
        .campo("p")
        .and_then(Valor::como_lista)
        .expect("texto sin 't' ni 'p'");
    let muestra = muestra_real();
    partes
        .iter()
        .map(|i| muestra[i.como_numero().expect("índice") as usize].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Un lote de puntuación: lo que hizo `rankAll` de Node.
pub struct CasoPuntuacion {
    pub etiqueta: String,
    pub consulta: String,
    pub docs: Vec<String>,
    /// Tokens de cada pareja completa según Node (símbolos especiales incluidos).
    pub longitudes: Vec<usize>,
    /// Puntuaciones de Node; `None` si Node rechazó el lote.
    pub scores: Option<Vec<f64>>,
    pub error: Option<String>,
    pub ms_node: f64,
}

/// Una referencia completa (sintética o real).
pub struct Referencia {
    pub contexto: usize,
    /// Texto suelto y los ids que da Node (`tokenize(texto, false)`).
    pub textos: Vec<(String, Vec<u32>)>,
    /// Consulta, documento y entrada completa de la pareja según Node.
    pub parejas: Vec<(String, String, Vec<u32>)>,
    pub puntuaciones: Vec<CasoPuntuacion>,
}

fn leer_referencia(ruta: &Path) -> Referencia {
    let r = leer_json(ruta);
    let lista = |nombre: &str| -> Vec<Valor> {
        r.campo(nombre)
            .and_then(Valor::como_lista)
            .unwrap_or_else(|| panic!("referencia sin '{nombre}'"))
            .to_vec()
    };
    Referencia {
        contexto: r
            .campo("contexto")
            .and_then(Valor::como_numero)
            .expect("contexto") as usize,
        textos: lista("textos")
            .iter()
            .map(|t| {
                (
                    resolver(t.campo("texto").expect("texto")),
                    vec_u32(t.campo("ids").expect("ids")),
                )
            })
            .collect(),
        parejas: lista("parejas")
            .iter()
            .map(|p| {
                (
                    resolver(p.campo("consulta").expect("consulta")),
                    resolver(p.campo("doc").expect("doc")),
                    vec_u32(p.campo("entrada").expect("entrada")),
                )
            })
            .collect(),
        puntuaciones: lista("puntuaciones")
            .iter()
            .map(|p| CasoPuntuacion {
                etiqueta: p
                    .campo("etiqueta")
                    .and_then(Valor::como_texto)
                    .expect("etiqueta")
                    .to_string(),
                consulta: resolver(p.campo("consulta").expect("consulta")),
                docs: p
                    .campo("docs")
                    .and_then(Valor::como_lista)
                    .expect("docs")
                    .iter()
                    .map(resolver)
                    .collect(),
                longitudes: p
                    .campo("longitudes")
                    .and_then(Valor::como_lista)
                    .expect("longitudes")
                    .iter()
                    .map(|n| n.como_numero().expect("longitud") as usize)
                    .collect(),
                scores: p
                    .campo("scores")
                    .and_then(Valor::como_lista)
                    .map(|l| l.iter().map(|n| n.como_numero().expect("score")).collect()),
                error: p
                    .campo("error")
                    .and_then(Valor::como_texto)
                    .map(str::to_string),
                ms_node: p
                    .campo("ms")
                    .and_then(Valor::como_numero)
                    .unwrap_or(f64::NAN),
            })
            .collect(),
    }
}

/// La referencia sintética (versionada).
pub fn referencia_sintetica() -> Referencia {
    leer_referencia(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/datos/reranker_sintetico.json"),
    )
}

/// La referencia sobre los textos reales (fuera del repo).
pub fn referencia_real() -> Referencia {
    leer_referencia(&PathBuf::from(variable(
        REF_RERANKER_REAL,
        "referencia-reranker-real.json (salida de tests/datos/gen_reranker.mjs)",
    )))
}

/// Posiciones de `v` de mayor a menor puntuación; los empates conservan el orden original
/// (el criterio de `applyRerank` de `src/reranker.js`).
pub fn orden_desc(v: &[f64]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..v.len()).collect();
    idx.sort_by(|a, b| v[*b].total_cmp(&v[*a]).then(a.cmp(b)));
    idx
}

/// Rangos (1 = el mayor) con los empates repartidos por la media.
fn rangos(v: &[f64]) -> Vec<f64> {
    let orden = orden_desc(v);
    let mut r = vec![0.0; v.len()];
    let mut i = 0;
    while i < orden.len() {
        let mut j = i;
        while j + 1 < orden.len() && v[orden[j + 1]] == v[orden[i]] {
            j += 1;
        }
        let medio = (i + j) as f64 / 2.0 + 1.0;
        for k in i..=j {
            r[orden[k]] = medio;
        }
        i = j + 1;
    }
    r
}

/// Correlación de rangos de Spearman (1 = mismo orden).
pub fn spearman(a: &[f64], b: &[f64]) -> f64 {
    let (ra, rb) = (rangos(a), rangos(b));
    let n = ra.len() as f64;
    let (ma, mb) = (ra.iter().sum::<f64>() / n, rb.iter().sum::<f64>() / n);
    let (mut cov, mut va, mut vb) = (0.0, 0.0, 0.0);
    for (x, y) in ra.iter().zip(&rb) {
        cov += (x - ma) * (y - mb);
        va += (x - ma) * (x - ma);
        vb += (y - mb) * (y - mb);
    }
    if va == 0.0 || vb == 0.0 {
        // Un orden constante (todos empatados) coincide solo con otro igual de constante.
        return if va == vb { 1.0 } else { 0.0 };
    }
    cov / (va.sqrt() * vb.sqrt())
}

/// Mayor diferencia de puntuación de Node entre dos documentos que Rust ordena al revés
/// que Node (0 si el orden coincide): si es del tamaño del ruido numérico, la diferencia
/// de orden es un empate y no un error del modelo.
pub fn mayor_inversion(node: &[f64], rust: &[f64]) -> f64 {
    let mut m: f64 = 0.0;
    for i in 0..node.len() {
        for j in i + 1..node.len() {
            let (dn, dr) = (node[i] - node[j], rust[i] - rust[j]);
            if dn * dr < 0.0 || (dn == 0.0) != (dr == 0.0) {
                m = m.max(dn.abs());
            }
        }
    }
    m
}
