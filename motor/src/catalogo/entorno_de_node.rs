//! D-731: cómo leía Node cada variable numérica del `.env`, como DATO por variable, para llevar
//! el entorno de los oráculos congelados de Node al texto que da a Rust el mismo efecto. Es el
//! único dueño de esa traducción; lo usan todas las pruebas diferenciales que fijan entornos.
//! Solo existe en pruebas (o con `volcados-de-pruebas`, como el resto de lo congelado de Node).
//!
//! Cada variable declara su FAMILIA de lectura en Node (`parseInt`, `parseFloat`, `Number`) y el
//! AJUSTE que le aplicaba después (qué valores caían al de por defecto). De ahí sale el valor
//! efectivo de Node; si Rust admite ese mismo valor ([`crate::config::Config::numero`] lo daría
//! tal cual) el caso es comparable con ese texto, y si no (fuera del tipo o del rango del catálogo,
//! o un `NaN` que Node arrastraba) el caso NO es comparable: quien prueba lo salta y lo cuenta.
//!
//! Puerta: [`traducir`], [`Traduccion`].

use crate::catalogo::valores::{leer_numero, LecturaNumero};
use crate::compat_js::{analizar_entero_js, analizar_flotante_js, numero_js};
use crate::json::numero_a_texto;

/// Cómo convertía Node el texto en número.
#[derive(Debug, Clone, Copy)]
enum Lectura {
    /// `parseInt(v, 10)`: el prefijo entero (`"12abc"` es 12).
    ParseInt,
    /// `parseFloat(v)`: el prefijo decimal.
    ParseFloat,
    /// `Number(v)`: el texto entero (`" "` es 0, `"0x10"` es 16).
    Number,
}

/// Qué hacía Node con el número leído.
#[derive(Debug, Clone, Copy)]
enum Ajuste {
    /// Lo usaba tal cual; un `NaN` seguía adelante (no hay efecto equivalente en Rust).
    NanQueda,
    /// `NaN` caía al de por defecto.
    DefectoSiNan,
    /// `NaN`, 0 o negativo caían al de por defecto (`intEnv`).
    DefectoSiNoPositivo,
    /// `NaN` o negativo caían al de por defecto.
    DefectoSiNegativo,
    /// `NaN` o no finito o negativo caían al de por defecto (`Number` de los taps).
    DefectoSiNoFinitoONegativo,
    /// `NaN` o menor que 1 caían al de por defecto.
    DefectoSiMenorQueUno,
    /// `x || defecto`: `NaN` y 0 caían al de por defecto.
    DefectoSiFalsy,
    /// Como [`Ajuste::DefectoSiFalsy`], y un negativo dejaba el cerrojo sin vigencia, que en Rust
    /// es la ventana 0.
    DefectoSiFalsyNegativoEsCero,
}

/// Familia y ajuste de cada variable que fijan los oráculos.
const LECTURAS: &[(&str, Lectura, Ajuste)] = &[
    (
        "ENGRAM_TAP_REARM_MIN",
        Lectura::Number,
        Ajuste::DefectoSiNoFinitoONegativo,
    ),
    (
        "ENGRAM_STOP_HOOK_INTERVAL_SECS",
        Lectura::ParseInt,
        Ajuste::DefectoSiFalsyNegativoEsCero,
    ),
    ("ENGRAM_HIVE_TOP_N", Lectura::ParseInt, Ajuste::DefectoSiNan),
    (
        "ENGRAM_HIVE_MATCH_THRESHOLD",
        Lectura::ParseFloat,
        Ajuste::DefectoSiNan,
    ),
    (
        "MCP_MEMORY_HOOK_TARGET_BYTES",
        Lectura::ParseInt,
        Ajuste::DefectoSiFalsy,
    ),
    (
        "MCP_MEMORY_HOOK_FRESH_DAYS",
        Lectura::ParseInt,
        Ajuste::NanQueda,
    ),
    (
        "MCP_MEMORY_HOOK_STALE_DAYS",
        Lectura::ParseInt,
        Ajuste::NanQueda,
    ),
    (
        "MCP_MEMORY_HOOK_REFINE_DAYS_MIN",
        Lectura::ParseInt,
        Ajuste::NanQueda,
    ),
    (
        "MCP_MEMORY_HOOK_STALE_SMELL_DAYS",
        Lectura::ParseInt,
        Ajuste::NanQueda,
    ),
    (
        "MCP_MEMORY_HOOK_REFINE_SIM_DELTA",
        Lectura::ParseFloat,
        Ajuste::NanQueda,
    ),
    (
        "MCP_MEMORY_HOOK_TIEBREAK_SCORE_DELTA",
        Lectura::ParseFloat,
        Ajuste::NanQueda,
    ),
    (
        "MCP_MEMORY_HOOK_STALE_SMELL_VOLATILITY",
        Lectura::ParseFloat,
        Ajuste::NanQueda,
    ),
    (
        "ENGRAM_HYGIENE_WARN_TOKENS",
        Lectura::ParseInt,
        Ajuste::DefectoSiNoPositivo,
    ),
    (
        "ENGRAM_HYGIENE_ALERT_TOKENS",
        Lectura::ParseInt,
        Ajuste::DefectoSiNoPositivo,
    ),
    (
        "ENGRAM_CONTEXT_WINDOW_TOKENS",
        Lectura::ParseInt,
        Ajuste::DefectoSiNoPositivo,
    ),
    (
        "ENGRAM_AUTO_DEPTH_SIM",
        Lectura::ParseFloat,
        Ajuste::NanQueda,
    ),
    (
        "ENGRAM_AUTO_DEPTH_POOL",
        Lectura::ParseInt,
        Ajuste::NanQueda,
    ),
    (
        "ENGRAM_AUTO_DEPTH_ALPHA",
        Lectura::ParseFloat,
        Ajuste::NanQueda,
    ),
    (
        "ENGRAM_AUTO_DEPTH_RELAX",
        Lectura::ParseFloat,
        Ajuste::NanQueda,
    ),
    (
        "ENGRAM_KNN_POOL",
        Lectura::ParseInt,
        Ajuste::DefectoSiMenorQueUno,
    ),
    ("ENGRAM_ALPHA", Lectura::ParseFloat, Ajuste::NanQueda),
    ("ENGRAM_BETA", Lectura::ParseFloat, Ajuste::NanQueda),
    ("ENGRAM_GAMMA", Lectura::ParseFloat, Ajuste::NanQueda),
    ("ENGRAM_DELTA", Lectura::ParseFloat, Ajuste::NanQueda),
    (
        "ENGRAM_DUAL_SIGMOID_K",
        Lectura::ParseFloat,
        Ajuste::NanQueda,
    ),
    ("ENGRAM_BAND", Lectura::ParseFloat, Ajuste::NanQueda),
    ("ENGRAM_RRF_K", Lectura::ParseInt, Ajuste::NanQueda),
    (
        "ENGRAM_WHITEN_K",
        Lectura::ParseInt,
        Ajuste::DefectoSiNoPositivo,
    ),
    (
        "MCP_MEMORY_DEFAULT_TOP_K",
        Lectura::ParseInt,
        Ajuste::DefectoSiNoPositivo,
    ),
    (
        "MCP_MEMORY_DEFAULT_THRESHOLD",
        Lectura::ParseFloat,
        Ajuste::DefectoSiNan,
    ),
    (
        "ENGRAM_RERANK_POOL",
        Lectura::ParseInt,
        Ajuste::DefectoSiNoPositivo,
    ),
    (
        "ENGRAM_RERANK_TRUNC",
        Lectura::ParseInt,
        Ajuste::DefectoSiNoPositivo,
    ),
    (
        "ENGRAM_RERANK_CPU_MS",
        Lectura::ParseInt,
        Ajuste::DefectoSiNegativo,
    ),
    (
        "ENGRAM_EXPAND_LIMIT",
        Lectura::ParseInt,
        Ajuste::DefectoSiNoPositivo,
    ),
    (
        "ENGRAM_EXPAND_SEEDS",
        Lectura::ParseInt,
        Ajuste::DefectoSiNoPositivo,
    ),
    (
        "ENGRAM_FULL_LIMIT",
        Lectura::ParseInt,
        Ajuste::DefectoSiNegativo,
    ),
    (
        "ENGRAM_BAND_DELTA",
        Lectura::ParseFloat,
        Ajuste::DefectoSiNoPositivo,
    ),
    (
        "ENGRAM_BAND_FLOOR",
        Lectura::ParseFloat,
        Ajuste::DefectoSiNan,
    ),
];

/// Valores concretos con un equivalente que la regla general no encuentra: (variable, valor de
/// Node, texto para Rust). `parseFloat('basura')` es `NaN` y contra `NaN` ninguna similitud llega
/// al umbral (nunca avisaba de casi duplicados); el umbral 1 tampoco lo alcanza ninguna similitud
/// de los casos.
const EXACTOS: &[(&str, &str, &str)] = &[("MCP_MEMORY_REMEMBER_ALERT_THRESHOLD", "basura", "1")];

/// Lo que recibe Rust para comportarse como Node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Traduccion {
    /// Este texto (vacío = «como si faltara»: rige el de por defecto, igual que en Node).
    Texto(String),
    /// Node hacía algo que Rust no puede reproducir con ningún valor admitido: no se compara.
    NoComparable,
}

/// Traduce el `valor` que Node tenía en `clave`. Una variable sin fila se pasa tal cual.
pub fn traducir(clave: &str, valor: &str) -> Traduccion {
    if let Some((_, _, rust)) = EXACTOS.iter().find(|(k, n, _)| *k == clave && *n == valor) {
        return Traduccion::Texto((*rust).to_string());
    }
    let Some((_, lectura, ajuste)) = LECTURAS.iter().find(|(k, _, _)| *k == clave) else {
        return Traduccion::Texto(valor.to_string());
    };
    if valor.is_empty() {
        return Traduccion::Texto(String::new());
    }
    let n = match lectura {
        Lectura::ParseInt => analizar_entero_js(valor),
        Lectura::ParseFloat => analizar_flotante_js(valor),
        Lectura::Number => numero_js(valor),
    };
    let defecto = match ajuste {
        Ajuste::NanQueda => {
            if n.is_nan() {
                return Traduccion::NoComparable;
            }
            false
        }
        Ajuste::DefectoSiNan => n.is_nan(),
        Ajuste::DefectoSiNoPositivo => n.is_nan() || n <= 0.0,
        Ajuste::DefectoSiNegativo => n.is_nan() || n < 0.0,
        Ajuste::DefectoSiNoFinitoONegativo => !(n.is_finite() && n >= 0.0),
        Ajuste::DefectoSiMenorQueUno => n.is_nan() || n < 1.0,
        Ajuste::DefectoSiFalsy => n.is_nan() || n == 0.0,
        Ajuste::DefectoSiFalsyNegativoEsCero => {
            if n < 0.0 {
                return Traduccion::Texto("0".to_string());
            }
            n.is_nan() || n == 0.0
        }
    };
    if defecto {
        return Traduccion::Texto(String::new());
    }
    let texto = numero_a_texto(n);
    match leer_numero(clave, &texto) {
        Ok(LecturaNumero::Valida(x)) if x == n => Traduccion::Texto(texto),
        // Una entrada que recorta da otro número, pero el mismo que daba Rust antes (D-713).
        Ok(LecturaNumero::Recortada { .. }) => Traduccion::Texto(texto),
        _ => Traduccion::NoComparable,
    }
}
