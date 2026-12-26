//! Declaración y lectura de la línea de órdenes de `engram evaluar` (porte de `parseCli` de
//! `bin/eval.js`). La gramática es la de `crate::argumentos`: lo desconocido se rechaza (Node lo
//! ignoraba) y el valor de una opción no puede empezar por `-`. Las numéricas se leen con
//! `parseInt`, y lo que Node dejaba pasar con valores sin sentido (`--k abc` seguía con `NaN` y
//! devolvía basura) aquí es un error de uso: medir con un corte inventado no tiene interpretación.
//!
//! Puerta pública: [`GRAMATICA`], [`Opciones`], [`Barrido`] y [`analizar`].

use std::path::PathBuf;

use super::banco::Banco;
use super::ejecucion::Reordenado;
use super::modos::Modo;
use crate::argumentos::{Gramatica, Leidos, Opcion};
use crate::compat_js::{analizar_entero_js, analizar_flotante_js};
use crate::config::Config;
use crate::reranker::ajustes::Modo as ModoRerank;

/// Candidatos que se piden al recall si no se fija `--fetch` (y `k` no los sube).
const CANDIDATOS_POR_DEFECTO: usize = 10;
/// Corte por defecto.
const K_POR_DEFECTO: usize = 5;

/// El barrido del piso adaptativo (`--adaptive-sweep`).
#[derive(Debug, Clone, PartialEq)]
pub struct Barrido {
    /// Arranques estrictos a comparar contra el brazo sin piso adaptativo.
    pub estrictos: Vec<f64>,
    /// `target_n` del piso adaptativo.
    pub objetivo: usize,
}

/// Opciones ya validadas.
#[derive(Debug, Clone, PartialEq)]
pub struct Opciones {
    /// Informe detallado por consulta (`--report`).
    pub informe: bool,
    /// Congelar el resultado como línea base (`--update-baseline`).
    pub actualizar: bool,
    /// Salida JSON (`--json`).
    pub json: bool,
    /// Corte de precisión, recall y nDCG (`--k`).
    pub k: usize,
    /// Candidatos pedidos al recall (`--fetch`, o `max(10, k)`).
    pub candidatos: usize,
    /// Modo de evaluación.
    pub modo: Modo,
    /// Banco (`--golden`).
    pub banco: Banco,
    /// Base explícita (`--db`). `None` y sin `--live`: el corpus congelado del banco si existe.
    pub db: Option<PathBuf>,
    /// `--live` explícito: nunca el corpus congelado.
    pub vivo: bool,
    /// Congelar el corpus vivo como fixture (`--snapshot-corpus`).
    pub instantanea: bool,
    /// Intervalos de confianza por bootstrap (`--ci [B]`): `Some(remuestreos)`.
    pub ci: Option<usize>,
    /// Barrido del piso adaptativo.
    pub barrido: Option<Barrido>,
    /// Reordenación con el reranker.
    pub reordenado: Option<Reordenado>,
}

/// Declaración de la orden: de aquí salen la lectura de argumentos y la ayuda.
pub static GRAMATICA: Gramatica = Gramatica::nueva("evaluar", "banco de calidad del recall")
    .con_detalle(
        "Mide el recall contra el banco de preguntas (`tests/fixtures/`). El modo hook ignora --fetch\n(usa su top_k de producción). Con --adaptive-sweep emula la herramienta MCP y compara arranques\nestrictos del piso adaptativo contra el brazo sin piso (sin gate de baseline).",
    )
    .con_opciones(&[
        Opcion::valor("golden", "v1|v2", "Banco de preguntas (por defecto v1)."),
        Opcion::valor(
            "mode",
            "pure|hook|dual|rrf|banded|whiten",
            "Modo de evaluación (por defecto pure; ENGRAM_EVAL_DUAL=1 da dual).",
        ),
        Opcion::bandera("report", "Informe detallado por consulta."),
        Opcion::bandera(
            "update-baseline",
            "Congela el resultado como línea base.",
        ),
        Opcion::JSON,
        Opcion::valor(
            "k",
            "N",
            "Corte de precisión, recall y nDCG (por defecto 5).",
        ),
        Opcion::valor(
            "fetch",
            "N",
            "Candidatos pedidos al recall (por defecto max(10, k)). Súbelo con --k para medir la CURVA recall@k.",
        ),
        Opcion::valor_opcional(
            "ci",
            "B",
            "Intervalos de confianza por bootstrap con B remuestreos (por defecto 1000).",
        ),
        Opcion::bandera("separability", "Aceptada por compatibilidad: no hace nada."),
        Opcion::valor(
            "db",
            "ruta",
            "Base explícita (sin ella ni --live, el corpus congelado del banco si existe).",
        ),
        Opcion::bandera("live", "Usa el corpus vivo, nunca el congelado."),
        Opcion::bandera(
            "snapshot-corpus",
            "Congela el corpus vivo como fixture del banco.",
        ),
        Opcion::bandera("rerank", "Reordena con el reranker."),
        Opcion::valor("rerank-pool", "N", "Con --rerank: tamaño del conjunto a reordenar."),
        Opcion::valor("rerank-words", "N", "Con --rerank: candidatos por palabras que se añaden al conjunto (0, ninguno)."),
        Opcion::valor("rerank-trunc", "N", "Con --rerank: recorte de cada documento."),
        Opcion::valor("rerank-mode", "rrf|replace", "Con --rerank: cómo combina las dos puntuaciones."),
        Opcion::valor_opcional(
            "adaptive-sweep",
            "arranques",
            "Barrido del piso adaptativo con esa lista (por defecto 0.85,0.88,0.9,0.92).",
        ),
        Opcion::valor(
            "adaptive-target",
            "N",
            "Con --adaptive-sweep: `target_n` del piso (por defecto 5).",
        ),
    ])
    .con_excluyentes(&[&["db", "live"]]);

/// `parseInt(valor, 10)` de un valor opcional: `NaN` si falta.
fn entero(v: Option<&str>) -> f64 {
    v.map_or(f64::NAN, analizar_entero_js)
}

/// ¿Es una lista de arranques `0.85,0.9`? (`/^[\d.]+(,[\d.]+)*$/`).
fn es_lista_de_numeros(t: &str) -> bool {
    !t.is_empty()
        && t.split(',')
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// Entero finito ≥ `minimo` como `usize`, o `None`.
fn como_usize(x: f64, minimo: f64) -> Option<usize> {
    (x.is_finite() && x.fract() == 0.0 && x >= minimo && x < 9.0e15).then_some(x as usize)
}

/// Interpreta lo leído. `Err` es el motivo de uso (sin salto de línea final).
///
/// # Errors
/// El motivo de uso si una opción tiene un valor inválido o dos opciones son incompatibles.
pub fn analizar(l: &Leidos, config: &Config) -> Result<Opciones, String> {
    let (informe, actualizar, json) = (l.hay("report"), l.hay("update-baseline"), l.hay("json"));
    let k = l
        .valor("k")
        .map_or(K_POR_DEFECTO as f64, |v| entero(Some(v)));
    let fetch = entero(l.valor("fetch"));
    let modo = l.valor("mode").map(str::to_owned);
    let banco = l.valor("golden").unwrap_or("v1").to_owned();
    // `--db` y `--live` no se combinan (la gramática lo impide): una de las dos, o ninguna.
    let db = l.valor("db").map(PathBuf::from);
    let (vivo, instantanea, rerank) = (l.hay("live"), l.hay("snapshot-corpus"), l.hay("rerank"));
    let ci = match l.hay("ci") {
        false => None,
        true => match l.valor("ci") {
            None => Some(1000),
            Some(t) => {
                Some(como_usize(entero(Some(t)), 1.0).ok_or("--ci debe ser un entero >= 1")?)
            }
        },
    };
    let barrido = l.hay("adaptive-sweep");
    let estrictos = match l.valor("adaptive-sweep") {
        None => None,
        Some(t) if es_lista_de_numeros(t) => {
            Some(t.split(',').map(analizar_flotante_js).collect::<Vec<f64>>())
        }
        Some(t) => {
            return Err(format!(
                "--adaptive-sweep: «{t}» no es una lista de arranques (ej. 0.85,0.9)"
            ))
        }
    };
    let objetivo = entero(l.valor("adaptive-target"));
    // `None` = la opción no se dio; `Some(NaN)` = se dio con un valor ilegible (error, como en
    // Node, donde `undefined` y `NaN` son cosas distintas).
    let pool = l.valor("rerank-pool").map(|v| entero(Some(v)));
    let palabras = l.valor("rerank-words").map(|v| entero(Some(v)));
    let recorte = l.valor("rerank-trunc").map(|v| entero(Some(v)));
    let modo_rerank = l.valor("rerank-mode").map(str::to_owned);

    // Compatibilidad con la variable histórica ENGRAM_EVAL_DUAL=1 cuando no hay `--mode`.
    let texto_modo = modo.unwrap_or_else(|| {
        if config.texto("ENGRAM_EVAL_DUAL") == Some("1") {
            "dual".to_owned()
        } else {
            "pure".to_owned()
        }
    });
    let modo = Modo::analizar(&texto_modo).ok_or_else(|| {
        format!("Modo inválido \"{texto_modo}\". Usa: pure | hook | dual | rrf\n")
    })?;
    let banco = Banco::analizar(&banco)
        .ok_or_else(|| format!("Banco inválido \"{banco}\". Usa: --golden v1 | v2\n"))?;
    let k = como_usize(k, 0.0).ok_or("--k debe ser un entero >= 0\n")?;

    let mut barrido_ok = None;
    if barrido {
        let estrictos = estrictos.unwrap_or_else(|| vec![0.85, 0.88, 0.90, 0.92]);
        let objetivo = if objetivo.is_nan() { 5.0 } else { objetivo };
        // El barrido es un EXPERIMENTO: emula la herramienta MCP y no congela línea base.
        if modo == Modo::Hook {
            return Err("--adaptive-sweep no es compatible con --mode hook (el hook tiene su propio filtro dinámico de producción).\n".to_owned());
        }
        if actualizar {
            return Err("--adaptive-sweep es un experimento: no congela baseline (quita --update-baseline).\n".to_owned());
        }
        if estrictos.iter().any(|v| !(*v > 0.0 && *v <= 1.0)) {
            return Err(
                "--adaptive-sweep: cada arranque estricto debe estar en (0, 1].\n".to_owned(),
            );
        }
        let objetivo =
            como_usize(objetivo, 0.0).ok_or("--adaptive-target debe ser un entero >= 0.\n")?;
        barrido_ok = Some(Barrido {
            estrictos,
            objetivo,
        });
    }

    // `--fetch` ausente o no numérico: se deriva como max(10, k), lo que conserva el
    // comportamiento histórico para k <= 10 y deja que --k mayor mida la CURVA recall@k.
    let candidatos = if fetch.is_finite() {
        como_usize(fetch, 1.0).ok_or("--fetch debe ser un entero >= 1\n")?
    } else {
        CANDIDATOS_POR_DEFECTO.max(k)
    };

    let reordenado = if rerank {
        let positivo = |x: Option<f64>, nombre: &str| -> Result<Option<usize>, String> {
            let Some(x) = x else { return Ok(None) };
            como_usize(x, 1.0)
                .map(Some)
                .ok_or_else(|| format!("--{nombre} debe ser entero > 0\n"))
        };
        let modo = match modo_rerank.as_deref() {
            None => None,
            Some("rrf") => Some(ModoRerank::Rrf),
            Some("replace") => Some(ModoRerank::Replace),
            Some(_) => return Err("--rerank-mode debe ser rrf | replace\n".to_owned()),
        };
        Some(Reordenado {
            pool: positivo(pool, "rerank-pool")?,
            palabras: match palabras {
                None => None,
                Some(n) => {
                    Some(como_usize(n, 0.0).ok_or("--rerank-words debe ser un entero >= 0\n")?)
                }
            },
            recorte: positivo(recorte, "rerank-trunc")?,
            modo,
        })
    } else {
        None
    };

    Ok(Opciones {
        informe,
        actualizar,
        json,
        k,
        candidatos,
        modo,
        banco,
        db,
        vivo,
        instantanea,
        ci,
        barrido: barrido_ok,
        reordenado,
    })
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::argumentos::Lectura;

    fn vacia() -> Config {
        Config::desde_pares::<[(&str, &str); 0], &str, &str>([])
    }

    fn a(args: &[&str]) -> Result<Opciones, String> {
        let v: Vec<String> = args.iter().map(|s| (*s).to_owned()).collect();
        match GRAMATICA.analizar(&v) {
            Lectura::Leidos(l) => analizar(&l, &vacia()),
            Lectura::Uso { motivo, .. } => Err(motivo),
            Lectura::Ayuda(_) => Err("ayuda".to_owned()),
        }
    }

    #[test]
    fn valores_por_defecto() {
        let o = a(&[]).unwrap();
        assert_eq!((o.k, o.candidatos, o.modo), (5, 10, Modo::Pure));
        assert_eq!(o.banco, Banco::V1);
    }

    #[test]
    fn k_alto_sube_los_candidatos_y_fetch_explicito_manda() {
        assert_eq!(a(&["--k", "50"]).map(|o| o.candidatos), Ok(50));
        assert_eq!(
            a(&["--k", "50", "--fetch", "7"]).map(|o| o.candidatos),
            Ok(7)
        );
    }

    #[test]
    fn errores_de_uso() {
        assert!(a(&["--mode", "x"]).is_err_and(|e| e.starts_with("Modo inválido \"x\"")));
        assert!(a(&["--golden", "v9"]).is_err_and(|e| e.contains("Banco inválido")));
        assert!(a(&["--k", "abc"]).is_err());
        assert!(a(&["--fetch", "0"]).is_err());
        assert!(a(&["--adaptive-sweep", "--mode", "hook"]).is_err());
        assert!(a(&["--adaptive-sweep", "1.5"]).is_err());
        assert!(a(&["--rerank", "--rerank-mode", "x"]).is_err());
        // Un valor ilegible NO equivale a no haberlo dado (en Node, `NaN` frente a `undefined`).
        assert!(a(&["--rerank", "--rerank-trunc", "x"]).is_err());
        assert!(a(&["--rerank", "--rerank-pool"]).is_err());
        assert!(a(&["--rerank"]).is_ok());
    }

    #[test]
    fn ci_y_barrido_consumen_su_valor_solo_si_es_numerico() {
        assert_eq!(a(&["--ci"]).map(|o| o.ci), Ok(Some(1000)));
        assert_eq!(
            a(&["--ci", "200", "--report"]).map(|o| (o.ci, o.informe)),
            Ok((Some(200), true))
        );
        let b = a(&["--adaptive-sweep", "0.9,0.95"]).map(|o| o.barrido);
        assert_eq!(
            b,
            Ok(Some(Barrido {
                estrictos: vec![0.9, 0.95],
                objetivo: 5
            }))
        );
    }
}
