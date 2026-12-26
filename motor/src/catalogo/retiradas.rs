//! Las entradas del catálogo de Node que Rust retiró por no tener lector (nadie las lee en
//! el motor, el ejecutable, la extensión ni la web). Solo existe para las pruebas diferenciales
//! contra los oráculos CONGELADOS de Node, que listan el catálogo de 135 entradas: es el ÚNICO
//! dueño de la lista y de cómo se lleva una respuesta de Node a la forma de Rust.
//!
//! Un `.env` de usuario que aún las lleve no falla: el lector las ignora, el instalador no las
//! siembra (no están en el catálogo) y el relevo copia el fichero tal cual (ya no son rutas que
//! traducir).
//!
//! También las entradas que Rust AÑADIÓ y Node no tenía (la decisión 27: diales que el código leía
//! sin catalogar), que hay que quitar de la respuesta de Rust para compararla con la de Node.
//!
//! Puerta: [`CLAVES_RETIRADAS`], [`CLAVES_NUEVAS`], [`es_retirada`], [`a_forma_de_rust`],
//! [`sin_claves_nuevas`] y [`catalogo_de_node`].

use super::{cargar, Catalogo};
use crate::error::ErrorRecursos;
use crate::json::{leer, Valor};

/// Las diecisiete claves retiradas.
pub const CLAVES_RETIRADAS: [&str; 17] = [
    "ENGRAM_HOT_RELOAD",
    "ENGRAM_PANEL_PORT",
    "ENGRAM_HIVE_OAUTH_CLIENT_ID",
    "ENGRAM_HIVE_OAUTH_CLIENT_SECRET",
    "ENGRAM_HIVE_ICE",
    "ENGRAM_TELEMETRY_AUTOPUSH",
    "ENGRAM_TELEMETRY_DIR",
    "ENGRAM_DISABLE_TELEMETRY_NOTICE",
    "HF_TOKEN",
    // Umbral y tope del recall del arranque del subagente, que ya no consulta el corpus.
    "MCP_MEMORY_SUBAGENT_THRESHOLD",
    "MCP_MEMORY_SUBAGENT_TOP_K",
    // Avisos de mantenimiento del corpus que salieron del arranque y los enseña `engram verificar`.
    "ENGRAM_DISABLE_TOPIC_NOTICE",
    "ENGRAM_DISABLE_PENDING_HARVEST_NOTICE",
    // Umbrales y ventana del aviso de higiene por tamaño de contexto, que ya no existe.
    "ENGRAM_HYGIENE_WARN_TOKENS",
    "ENGRAM_HYGIENE_ALERT_TOKENS",
    "ENGRAM_CONTEXT_WINDOW_TOKENS",
    // El interruptor de ese mismo aviso.
    "ENGRAM_SESSION_HYGIENE",
];

/// Las doce entradas que Node no tenía: las ocho de la decisión 27, la del freno de las capas de
/// preferencias, la de quién abre el panel, la de los pendientes y la de los candidatos por palabras.
pub const CLAVES_NUEVAS: [&str; 12] = [
    "ENGRAM_RECALL_RELATIVE_CUT",
    "ENGRAM_RERANK_FULL_MIN",
    "ENGRAM_HOOKSTATS_LIFT_SANO",
    "ENGRAM_HOOKSTATS_IMP_FLOOR",
    "ENGRAM_HOOKSTATS_IMP_BASELINE",
    "ENGRAM_HOOKSTATS_UBICUO_PCT",
    "ENGRAM_HOOKSTATS_MIN_TURNS",
    "ENGRAM_AGENTS_MD",
    // 5.1.0: interruptor del freno y la guarda de turno de las capas de preferencias.
    "ENGRAM_FRENO_CAPAS",
    // Quita la comprobación de qué usuario abre el panel, que Node no hacía.
    "ENGRAM_PANEL_SIN_COMPROBAR_DUENO",
    // Node no decía los pendientes con el primer mensaje.
    "ENGRAM_PENDIENTES_DISABLE",
    // Node no añadía candidatos por palabras al reranker.
    "ENGRAM_RERANK_WORDS",
];

/// Quita de la respuesta de RUST las filas de [`CLAVES_NUEVAS`] (las que Node no podía listar).
/// Devuelve si cambió algo.
pub fn sin_claves_nuevas(v: &mut Valor) -> bool {
    quitar_filas(v, &|clave| CLAVES_NUEVAS.contains(&clave), &|t| {
        t.to_string()
    })
}

/// ¿`clave` es una de las retiradas?
pub fn es_retirada(clave: &str) -> bool {
    CLAVES_RETIRADAS.contains(&clave)
}

/// Lleva una respuesta de Node a la forma que tendría en Rust: quita de toda lista los objetos
/// cuya `key` es una clave retirada (las filas del catálogo y del listado del `.env`) y pasa cada
/// texto por `textos` (la tabla única de textos divergentes de las pruebas, que no se compila en
/// el producto y por eso llega como parámetro). Devuelve si cambió algo.
pub fn a_forma_de_rust(v: &mut Valor, textos: &dyn Fn(&str) -> String) -> bool {
    quitar_filas(v, &es_retirada, textos)
}

/// Quita de toda lista los objetos cuya `key` cumple `quitar` y pasa cada texto por `textos`.
fn quitar_filas(
    v: &mut Valor,
    quitar: &dyn Fn(&str) -> bool,
    textos: &dyn Fn(&str) -> String,
) -> bool {
    match v {
        Valor::Lista(l) => {
            let antes = l.len();
            l.retain(|x| {
                !x.campo("key")
                    .and_then(Valor::como_texto)
                    .is_some_and(quitar)
            });
            let mut cambio = l.len() != antes;
            for x in l.iter_mut() {
                cambio |= quitar_filas(x, quitar, textos);
            }
            cambio
        }
        Valor::Objeto(o) => {
            let claves: Vec<String> = o.iter().map(|(k, _)| k.to_string()).collect();
            let mut cambio = false;
            for k in claves {
                if let Some(x) = o.obtener_mut(&k) {
                    cambio |= quitar_filas(x, quitar, textos);
                }
            }
            cambio
        }
        Valor::Texto(t) => {
            let nuevo = textos(t);
            let cambio = nuevo != *t;
            *t = nuevo;
            cambio
        }
        _ => false,
    }
}

/// El catálogo de Node (las 135 entradas, con sus textos), cargado con el MISMO cargador que el de
/// Rust desde su copia congelada (`motor/tests/datos/env_catalog_node.json`, el
/// `recursos/env-catalog.json` anterior a esa retirada). Con él las pruebas diferenciales ejercen la
/// lógica de Rust (validar, proyectar, listar y aplicar) sobre los datos que tenía Node, y la
/// diferencia de datos queda aparte, declarada aquí.
///
/// # Errors
///
/// [`ErrorRecursos`] si el texto no es un catálogo válido.
pub fn catalogo_de_node(texto: &str) -> Result<Catalogo, ErrorRecursos> {
    let d = leer(texto).map_err(|e| {
        crate::recursos::forma(crate::recursos::Fichero::CatalogoEnv, e.to_string())
    })?;
    cargar(&d)
}
