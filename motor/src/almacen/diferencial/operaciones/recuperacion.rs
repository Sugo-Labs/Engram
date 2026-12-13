//! Operaciones del arnés sobre la recuperación (`Retrieval.js`, `bridges.js` y el canal léxico):
//! traducen los argumentos del guion a `almacen::recuperacion` y devuelven el JSON exacto de la
//! operación homónima de `operaciones_node.mjs`.
//!
//! Qué compara `recall`: SOLO la parte del almacén. El scoring y la selección (pesos, dual, RRF,
//! bandas, piso adaptativo, profundidad automática) son de `motor::recall` y se comparan contra el
//! `recall()` real en `motor/tests/recall_puntuacion_diferencial.rs` y
//! `motor/tests/recall_pool_diferencial.rs`; esta operación es el recall NEUTRO (sin ninguna palanca de scoring), cuyo resultado es la fila de
//! cada candidato, su distancia y su similitud, y por eso el lado de Node proyecta el resultado de
//! `Retrieval.recall` a esos campos. Cualquier opción que sea scoring hace FALLAR la operación en voz
//! alta en vez de compararse contra un valor inventado; `refresh` debe ser `false` (el refresco por
//! exposición es de `uso` y tiene su propia operación y su propio guion).
//!
//! Umbrales, topes y tamaño del pool: los de `recall::{pool, umbral}`, que son los de Node sin
//! variables de entorno (el aislamiento del generador las elimina; con `ENGRAM_ORGANIC_THRESHOLDS` el umbral sería el orgánico del backend, y eso es
//! política de dominio, no del almacén).

use super::comun::{
    entero_js, id_entero_js, ids_enteros, numero_opcional, opciones, texto_opcional,
};
use super::{vector_de_arg, ErrorOperacion, Registro};
use crate::almacen::recuperacion::{
    candidatos, candidatos_similares, hermanas_obsoletas, puentes, rango_lexico, topics_distintos,
    FiltrosRecall, OpcionesObsoletas, OpcionesPuentes,
};
use crate::almacen::{Almacen, IdMemoria};
use crate::compat_js::es_entero_js;
use crate::json::{Objeto, Valor as Json};
use crate::recall::{
    vecinos_a_pedir, PeticionDeVecinos, TOPE_DE_VECINOS, TOP_K_PREDETERMINADO,
    UMBRAL_PREDETERMINADO,
};
use std::num::NonZeroUsize;

/// `top_k` por defecto de los duplicados (`Retrieval.js:709`).
const TOP_K_DUPLICADOS: usize = 5;
/// Umbral de duplicados sin umbral orgánico (`Retrieval.js:710`).
const UMBRAL_DUPLICADOS: f64 = 0.92;
/// Umbral de las hermanas obsoletas sin umbral orgánico (`Retrieval.js:794`).
const UMBRAL_OBSOLETAS: f64 = 0.85;
/// Volatilidad mínima por defecto para oler (`Retrieval.js:791`).
const VOLATILIDAD_MINIMA: f64 = 0.5;
/// Tope de hermanas obsoletas por defecto (`Retrieval.js:792`).
const MAXIMO_OBSOLETAS: usize = 5;

/// Columnas que el recall de Node devuelve de la fila de la memoria y que el arnés compara (las que
/// seleccionaba `Retrieval.js:381`; el resto de su objeto es scoring o derivados como `*_iso`).
const COLUMNAS_DEL_RECALL: [&str; 27] = [
    "id",
    "project_scope",
    "sector",
    "topic",
    "trigger",
    "lesson",
    "evidence",
    "source_path",
    "type",
    "due_at",
    "cue_kind",
    "created_at",
    "updated_at",
    "superseded_by",
    "superseded_at",
    "supersede_reason",
    "importance",
    "volatility",
    "interaction_richness",
    "recall_count",
    "last_recalled_at",
    "last_seen_at",
    "last_useful_at",
    "generated_by_model",
    "generated_by_client",
    "generated_by_version",
    "generated_by_provider",
];

/// Opciones de `recall` que el recall neutro entiende: filtros duros, umbral y tamaño.
const OPCIONES_ADMITIDAS: [&str; 9] = [
    "top_k",
    "threshold",
    "sector",
    "topic",
    "project_scope",
    "include_superseded",
    "created_after",
    "created_before",
    "refresh",
];

/// Registra las operaciones de la recuperación.
pub(super) fn registrar(r: Registro) -> Registro {
    r.con("recall", op_recall)
        .con("topics_distintos", op_topics_distintos)
        .con("candidatos_similares", op_candidatos_similares)
        .con("hermanas_obsoletas", op_hermanas_obsoletas)
        .con("rango_lexico", op_rango_lexico)
        .con("puentes", op_puentes)
}

/// El vector del argumento `vector`.
fn vector_obligatorio(args: &Json) -> Result<Vec<f32>, ErrorOperacion> {
    vector_de_arg(
        args.campo("vector")
            .ok_or_else(|| ErrorOperacion::con_mensaje("falta el argumento «vector»"))?,
    )
}

/// `options.x ?? defecto` para un tamaño: un entero no negativo, o el valor por defecto.
fn tamano(o: &Json, campo: &str, defecto: usize) -> Result<usize, ErrorOperacion> {
    match numero_opcional(o, campo)? {
        None => Ok(defecto),
        Some(n) if n >= 0.0 && es_entero_js(n) => Ok(n as usize),
        Some(_) => Err(ErrorOperacion::con_mensaje(format!(
            "«{campo}» debe ser un entero no negativo en el arnés"
        ))),
    }
}

/// `Retrieval.recall` neutro: candidatos por vecinos y filtros, umbral y `top_k`, proyectados a las
/// columnas de la fila más `distance` y `similarity`.
fn op_recall(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let vector = vector_obligatorio(args)?;
    let o = opciones(args);
    if let Some(objeto) = o.como_objeto() {
        for (clave, _) in objeto.iter() {
            if !OPCIONES_ADMITIDAS.contains(&clave) {
                return Err(ErrorOperacion::con_mensaje(format!(
                    "el recall del arnés no admite la opción «{clave}»: es scoring del motor"
                )));
            }
        }
    }
    if o.campo("refresh").and_then(Json::como_booleano) != Some(false) {
        return Err(ErrorOperacion::con_mensaje(
            "el recall del arnés exige `refresh: false` (el refresco es de `uso`)",
        ));
    }
    let top_k = NonZeroUsize::new(tamano(o, "top_k", TOP_K_PREDETERMINADO)?)
        .ok_or_else(|| ErrorOperacion::con_mensaje("«top_k» debe ser positivo en el arnés"))?;
    let umbral = numero_opcional(o, "threshold")?.unwrap_or(UMBRAL_PREDETERMINADO);
    // `Number.isFinite`: un límite de fecha no numérico no filtra. El arnés solo pasa números.
    let finito = |campo| numero_opcional(o, campo).map(|n| n.filter(|v| v.is_finite()));
    let filtros = FiltrosRecall {
        sector: texto_opcional(o, "sector")?,
        topic: texto_opcional(o, "topic")?,
        project_scope: texto_opcional(o, "project_scope")?,
        incluir_supersedidas: o.campo("include_superseded").and_then(Json::como_booleano)
            == Some(true),
        creada_desde: finito("created_after")?,
        creada_hasta: finito("created_before")?,
    };
    // El tamaño del pool es el de `recall::pool` sin palancas: ni reordenado ni profundidad.
    let k = vecinos_a_pedir(&PeticionDeVecinos {
        top_k,
        reordena: false,
        hay_filtro_de_usuario: filtros.hay_filtro_de_usuario(),
        incluir_supersedidas: filtros.incluir_supersedidas,
        pool_del_reordenado: TOPE_DE_VECINOS,
        pool_de_profundidad: None,
    });
    let encontrados = a.leer(|l| candidatos(l, &vector, k, &filtros))?;
    let filas = encontrados
        .iter()
        .filter(|c| c.similitud() >= umbral)
        .take(top_k.get())
        .map(|c| {
            let Json::Objeto(todas) = c.memoria.a_json() else {
                return Json::Nulo;
            };
            let mut salida = Objeto::new();
            for columna in COLUMNAS_DEL_RECALL {
                if let Some(v) = todas.obtener(columna) {
                    salida.insertar(columna, v.clone());
                }
            }
            salida.insertar("distance", Json::Numero(f64::from(c.distancia)));
            salida.insertar("similarity", Json::Numero(c.similitud()));
            Json::Objeto(salida)
        })
        .collect();
    Ok(Json::Lista(filas))
}

/// `listDistinctTopics({include_superseded})`.
fn op_topics_distintos(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let incluir = opciones(args)
        .campo("include_superseded")
        .and_then(Json::como_booleano)
        == Some(true);
    let topics = a.leer(|l| topics_distintos(l, incluir))?;
    Ok(Json::Lista(topics.into_iter().map(Json::Texto).collect()))
}

/// `findSimilarCandidates(vector, {threshold, top_k, excludeId})`.
fn op_candidatos_similares(
    a: &mut Almacen,
    args: &Json,
    _reloj: i64,
) -> Result<Json, ErrorOperacion> {
    let vector = vector_obligatorio(args)?;
    let o = opciones(args);
    let top_k = tamano(o, "top_k", TOP_K_DUPLICADOS)?;
    let umbral = numero_opcional(o, "threshold")?.unwrap_or(UMBRAL_DUPLICADOS);
    let excluir = id_entero_js(o, "excludeId");
    let encontrados = a.leer(|l| candidatos_similares(l, &vector, top_k, excluir, umbral))?;
    Ok(Json::Lista(
        encontrados.iter().map(|c| c.a_json()).collect(),
    ))
}

/// `findStaleSiblings(vector, {topic, refCreatedAt, excludeIds, threshold, minVolatility, max})`.
fn op_hermanas_obsoletas(
    a: &mut Almacen,
    args: &Json,
    _reloj: i64,
) -> Result<Json, ErrorOperacion> {
    let vector = vector_obligatorio(args)?;
    let o = opciones(args);
    let excluir = ids_enteros(o, "excludeIds");
    let opts = OpcionesObsoletas {
        topic: texto_opcional(o, "topic")?,
        creada_referencia: numero_opcional(o, "refCreatedAt")?,
        excluir: &excluir,
        umbral: numero_opcional(o, "threshold")?.unwrap_or(UMBRAL_OBSOLETAS),
        volatilidad_minima: numero_opcional(o, "minVolatility")?.unwrap_or(VOLATILIDAD_MINIMA),
        maximo: tamano(o, "max", MAXIMO_OBSOLETAS)?,
    };
    let encontradas = a.leer(|l| hermanas_obsoletas(l, &vector, &opts))?;
    Ok(Json::Lista(
        encontradas.iter().map(|h| h.a_json()).collect(),
    ))
}

/// La consulta léxica del recall (`Retrieval.js:482-495`): `{texto, limite}` -> ids por BM25.
fn op_rango_lexico(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let texto = texto_opcional(args, "texto")?.unwrap_or("");
    let limite = tamano(args, "limite", TOPE_DE_VECINOS)?;
    let ids = a.leer(|l| rango_lexico(l, texto, limite))?;
    Ok(Json::Lista(
        ids.into_iter().map(IdMemoria::a_json).collect(),
    ))
}

/// `computeBridges(db, matches, {maxPairs, maxOutward, seeds})`.
fn op_puentes(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let ids = ids_enteros(args, "ids");
    let o = opciones(args);
    let por_defecto = OpcionesPuentes::default();
    // `Number.isInteger(x) && x >= 0 ? x : defecto`; para las semillas, `> 0`.
    let entero_no_negativo = |campo: &str, defecto: usize| {
        entero_js(o, campo)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(defecto)
    };
    let opts = OpcionesPuentes {
        max_pares: entero_no_negativo("maxPairs", por_defecto.max_pares),
        max_hacia_fuera: entero_no_negativo("maxOutward", por_defecto.max_hacia_fuera),
        semillas: entero_js(o, "seeds")
            .filter(|n| *n > 0)
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(por_defecto.semillas),
    };
    Ok(a.leer(|l| puentes(l, &ids, &opts))?.a_json())
}
