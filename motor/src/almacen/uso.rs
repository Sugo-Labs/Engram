//! Uso real de las memorias (`Usage.js` y el refresco por exposición de `ScoringPipeline.js`) y
//! la fórmula de riqueza de interacción (`embedding-helpers.js:115-145`).
//!
//! Dos señales distintas que no deben mezclarse (fix 0.17.1 de Node, corpus #460):
//! - EXPOSICIÓN (`recall_count`, `last_seen_at`): el recall o el hook sirvió la memoria.
//!   [`refrescar_por_exposicion`].
//! - UTILIDAD (`useful_sum`, `importance`, `last_useful_at`): el agente declara que moldeó su
//!   respuesta (`mark_useful`). [`marcar_util`] y [`marcar_util_lote`].
//!
//! La riqueza (`interaction_richness`) es la TASA de utilidad por exposición, suavizada y llevada
//! a `[0, 1]`: `0.5 + 0.5 · clamp(useful_sum / (recall_count + 5), -1, 1)`. Vive UNA sola vez, en
//! [`riqueza_interaccion`], y se registra como la función SQL `engram_riqueza(useful, recall)`
//! para los `UPDATE` que la recalculan sobre varias filas sin pasar por Rust. Causa raíz de que
//! sea función y no el «espejo SQL» de Node (`richnessSql`): Node tenía la fórmula escrita dos
//! veces (JavaScript y una cadena SQL) y solo un test impedía que divergieran; la función
//! registrada evalúa exactamente el mismo `f64` en el mismo orden (mismos bits) y la migración de
//! datos (`esquema/arreglos.rs`) la usa también, de modo que ya no hay segunda copia.
//!
//! Por qué `engram_riqueza(?, recall_count)` y no `interaction_richness = riqueza(useful_sum, ...)`:
//! SQLite evalúa el `SET` de un `UPDATE` con los valores PREVIOS de la fila (`Usage.js:34`), así
//! que quien cambia `useful_sum` o `recall_count` en la misma sentencia pasa el valor NUEVO como
//! argumento (el parámetro, o `recall_count + 1`) en vez de leer la columna.
//!
//! Los números se ligan como `REAL` (`NumeroJs`, especificación §3.8), igual que better-sqlite3.
//!
//! Puerta pública: [`riqueza_interaccion`], [`FORMULA_ID`], [`marcar_util`], [`marcar_util_lote`],
//! [`refrescar_por_exposicion`], [`Marca`], [`ResultadoMarca`], [`ResultadoLote`] y la función SQL
//! crate-local `riqueza_sql`.

use super::ciclo::cabeza_activa;
use super::grafo::registrar_corecall;
use super::id::{IdJs, IdMemoria};
use super::modelo::{ids_json, CampoFila};
use super::sqlite::{NumeroJs, Valor, ValorSql};
use super::transaccion::Transaccion;
use crate::error::ErrorAlmacen;
use crate::json::{numero_a_texto, objeto, Valor as Json};

/// Id de la fórmula vigente de `interaction_richness` (`RICHNESS_FORMULA_ID` de
/// `embedding-helpers.js:80`). Quien cambie la fórmula (o su prior) sube el id EN ESTE MISMO
/// FICHERO y todas las bases se recalculan solas en su siguiente transición (`arreglos.rs`).
pub const FORMULA_ID: &str = "usage-v1";

/// Prior de la tasa (`RICHNESS_PRIOR_N`, `embedding-helpers.js:80`): exposiciones «virtuales» que
/// suavizan la tasa de un Spark con pocas.
const PRIOR_N: f64 = 5.0;

/// Cuánto empuja `importance` cada punto de `value` (`Usage.js:25`).
const IMPORTANCIA_POR_USO: f64 = 0.02;
/// Techo y suelo de `importance` (`Usage.js:26-27`).
const IMPORTANCIA_MAXIMA: f64 = 0.99;
const IMPORTANCIA_MINIMA: f64 = 0.0;

/// `Usage.markUsed`, lectura previa (`Usage.js:89`).
const LEER_PARA_MARCAR: &str =
    "SELECT id, importance, recall_count, useful_sum, superseded_by FROM memories WHERE id = ?1";
/// `Usage.markUsed`, el `UPDATE` (`Usage.js:111`). `?2` es el `useful_sum` NUEVO y se reutiliza
/// como argumento de la riqueza: SQLite leería el viejo de la columna (ver la cabecera). Node liga
/// el mismo valor dos veces; `?2` y `?3` lo evitan. `recall_count` sí es el de la fila AL ESCRIBIR:
/// si otro proceso sumó una exposición desde el `SELECT` previo, cuenta.
const MARCAR: &str = "UPDATE memories SET importance = ?1, useful_sum = ?2, interaction_richness = engram_riqueza(?2, recall_count), last_recalled_at = ?3, last_useful_at = ?3 WHERE id = ?4";
/// `ScoringPipeline.stageRefresh`, con la recencia DESACOPLADA (`ScoringPipeline.js:172`): cuenta
/// la exposición (`last_seen_at` y `recall_count`) sin re-anclar `last_recalled_at`, que corta el
/// círculo vicioso de que lo más servido se sirva más. La lista de ids viaja como JSON
/// (`json_each`, §3.5): una sentencia para cualquier tamaño, sin construir SQL.
const REFRESCAR_DESACOPLADO: &str = "UPDATE memories SET last_seen_at = ?1, recall_count = recall_count + 1, interaction_richness = engram_riqueza(useful_sum, recall_count + 1) WHERE id IN (SELECT value FROM json_each(?2))";
/// `ScoringPipeline.stageRefresh`, recencia ligada (`ScoringPipeline.js:177`, flag apagado).
const REFRESCAR_LIGADO: &str = "UPDATE memories SET last_recalled_at = ?1, recall_count = recall_count + 1, interaction_richness = engram_riqueza(useful_sum, recall_count + 1) WHERE id IN (SELECT value FROM json_each(?2))";

/// `interactionRichness` (`embedding-helpers.js:115`): utilidad demostrada del Spark, en `[0, 1]`.
///
/// - Spark nuevo (0 marcas, 0 exposiciones): exactamente 0,5, el `DEFAULT` de la columna (por eso
///   el alta lo guarda como `riqueza_interaccion(0.0, 0.0)` y no como una constante suelta).
/// - Marcas útiles la suben hacia 1, las negativas la bajan hacia 0; una exposición sin marcas
///   diluye la tasa.
///
/// Entradas no finitas cuentan como 0 y las exposiciones negativas no existen (suelo en 0):
/// garantizan denominador `>= 5` (nunca división por cero) y que el resultado no sea NaN. El
/// orden de operaciones es el de Node y el del `SQL` que sustituye (`CAST(.. AS REAL) / (MAX(..,
/// 0) + 5)` y recorte `MAX(-1, MIN(1, ..))`), para dar los mismos bits.
pub fn riqueza_interaccion(useful_sum: f64, recall_count: f64) -> f64 {
    let util = if useful_sum.is_finite() {
        useful_sum
    } else {
        0.0
    };
    let exposiciones = if recall_count.is_finite() {
        recall_count.max(0.0)
    } else {
        0.0
    };
    let tasa = util / (exposiciones + PRIOR_N);
    0.5 + 0.5 * tasa.clamp(-1.0, 1.0)
}

/// `engram_riqueza(useful_sum, recall_count)` en SQL: [`riqueza_interaccion`] con la coerción de
/// SQLite (`COALESCE(x, 0)` para NULL; un texto no numérico vale 0, como `CAST(.. AS REAL)`).
/// Las columnas tienen afinidad numérica, así que en la práctica solo llegan NULL, enteros y
/// reales; el texto es inalcanzable y se trata por completitud.
pub(crate) fn riqueza_sql(args: &[ValorSql<'_>]) -> Result<Valor, String> {
    let numero = |v: &ValorSql<'_>| match v {
        ValorSql::Nulo => 0.0,
        ValorSql::Entero(n) => *n as f64,
        ValorSql::Real(n) => *n,
        ValorSql::Texto(t) => t.trim().parse::<f64>().unwrap_or(0.0),
    };
    match args {
        [useful, recall] => Ok(Valor::Real(riqueza_interaccion(
            numero(useful),
            numero(recall),
        ))),
        _ => Err("engram_riqueza espera dos argumentos".to_string()),
    }
}

/// Lo que devolvía `markUsed`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultadoMarca {
    /// Memoria marcada.
    pub id: IdMemoria,
    /// Importancia nueva, en `[0, 0.99]`.
    pub importance: f64,
    /// Acumulado de utilidad nuevo (puede ser negativo).
    pub useful_sum: f64,
    /// Exposiciones de la fila (no se tocan aquí; `None` si la columna era NULL).
    pub recall_count: Option<f64>,
    /// Marca temporal escrita en `last_recalled_at` y `last_useful_at`.
    pub ahora: i64,
    /// Si el id está supersedido, la cabeza de su cadena: se INFORMA sin redirigir (intuición del
    /// dueño, 2026-06-03: reforzar el eslabón marcado, no la cabeza).
    pub cabeza_si_supersedida: Option<IdMemoria>,
}

impl ResultadoMarca {
    /// La forma JSON de Node: `updated`, los números y, si procede, `superseded` y `head_id`.
    pub fn a_json(&self) -> Json {
        let mut o = crate::json::Objeto::new();
        o.insertar("updated", Json::Booleano(true));
        o.insertar("id", self.id.a_json());
        o.insertar("importance", Json::Numero(self.importance));
        o.insertar("useful_sum", Json::Numero(self.useful_sum));
        o.insertar("recall_count", CampoFila::a_json(&self.recall_count));
        o.insertar("last_recalled_at", Json::Numero(self.ahora as f64));
        o.insertar("last_useful_at", Json::Numero(self.ahora as f64));
        if let Some(cabeza) = self.cabeza_si_supersedida {
            o.insertar("superseded", Json::Booleano(true));
            o.insertar("head_id", cabeza.a_json());
        }
        Json::Objeto(o)
    }
}

/// Una marca de `markUsedBatch`. Los dos campos son `f64` porque llegan de JSON, que no
/// distingue enteros: la validación (`Number.isInteger`, rango) es parte del contrato y vive en
/// [`marcar_util`]. `NaN` representa «ausente o no numérico» (JavaScript lo rechaza igual).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Marca {
    /// Identificador de la memoria; JSON lo da como `f64`, `NaN` si falta.
    pub id: f64,
    /// Valor de utilidad en `[-1, 1]`; `NaN` si falta.
    pub valor: f64,
}

/// Lo que devolvía `markUsedBatch`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultadoLote {
    /// Una entrada por marca aplicada.
    pub resultados: Vec<ResultadoMarca>,
    /// Marcas rechazadas: el id tal cual llegó (`None` si no era un número) y el mensaje.
    pub errores: Vec<(Option<f64>, String)>,
    /// Pares de co-recall escritos (0 con menos de dos marcas útiles).
    pub pares_corecall: u64,
}

impl ResultadoLote {
    /// La forma JSON de Node: `updated`, `results`, `errors` y `corecall`.
    pub fn a_json(&self) -> Json {
        let errores = self
            .errores
            .iter()
            .map(|(id, mensaje)| {
                let mut o = crate::json::Objeto::new();
                if let Some(id) = id {
                    o.insertar("id", Json::Numero(*id));
                }
                o.insertar("error", Json::Texto(mensaje.clone()));
                Json::Objeto(o)
            })
            .collect();
        objeto([
            ("updated", Json::Numero(self.resultados.len() as f64)),
            (
                "results",
                Json::Lista(self.resultados.iter().map(ResultadoMarca::a_json).collect()),
            ),
            ("errors", Json::Lista(errores)),
            (
                "corecall",
                objeto([("pairs", Json::Numero(self.pares_corecall as f64))]),
            ),
        ])
    }
}

/// Refresco de Nivel 2: el agente declara que una memoria moldeó su respuesta (`markUsed`).
///
/// Efectos: `last_recalled_at` y `last_useful_at` = ahora; `useful_sum += valor`;
/// `importance += valor · 0,02` acotada a `[0, 0.99]`; `interaction_richness` recalculada en el
/// MISMO `UPDATE` sobre el `useful_sum` nuevo (la columna nunca queda desalineada con su fuente).
/// `recall_count` NO se toca (cuenta exposiciones, ya contadas en el recall) ni `updated_at`
/// (eso es cambio de CONTENIDO). Se permite marcar supersedidas (auditoría).
///
/// Mensajes y orden de comprobaciones: los de Node (`id`, luego `valor`, luego existencia).
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si `id` o `valor` no son válidos o la memoria no existe; también si
/// falla la escritura en SQLite.
pub fn marcar_util(
    t: &mut Transaccion<'_>,
    id: f64,
    valor: f64,
) -> Result<ResultadoMarca, ErrorAlmacen> {
    // Un entero ≥ 2^63 pasa la validación de Node y luego «no existe» (`IdJs::Inexistente`).
    let (id_js, id) = (
        id,
        match IdMemoria::clasificar_js(id) {
            IdJs::NoEntero => {
                return Err(ErrorAlmacen::regla(
                    "markMemoryUsed: id debe ser entero positivo",
                ))
            }
            IdJs::Inexistente(_) => None,
            IdJs::Valido(id) => Some(id),
        },
    );
    if valor.is_nan() {
        return Err(ErrorAlmacen::regla(
            "markMemoryUsed: value debe ser número en [-1.0, 1.0]",
        ));
    }
    if !(-1.0..=1.0).contains(&valor) {
        return Err(ErrorAlmacen::regla(format!(
            "markMemoryUsed: value={} fuera de [-1.0, 1.0]",
            numero_a_texto(valor)
        )));
    }
    let c = t.conexion();
    let fila = match id {
        Some(id) => c
            .preparar(LEER_PARA_MARCAR)?
            .una(&[&NumeroJs::from(id)], |f| {
                Ok((
                    f.opcional(1, |f, i| f.numero(i))?,
                    f.opcional(2, |f, i| f.numero(i))?,
                    f.opcional(3, |f, i| f.numero(i))?,
                    f.opcional(4, IdMemoria::leer)?,
                ))
            })?
            .map(|f| (id, f)),
        None => None,
    };
    let (id, (importancia, recall, util, supersedida_por)) = fila.ok_or_else(|| {
        ErrorAlmacen::regla(format!(
            "markMemoryUsed: memoria id={} no existe",
            numero_a_texto(id_js)
        ))
    })?;

    let ahora = t.lectura().ahora();
    // `null + x` en JavaScript vale `x`: una columna NULL cuenta como 0.
    let importancia_nueva = (importancia.unwrap_or(0.0) + valor * IMPORTANCIA_POR_USO)
        .clamp(IMPORTANCIA_MINIMA, IMPORTANCIA_MAXIMA);
    let util_nuevo = util.unwrap_or(0.0) + valor;
    c.preparar(MARCAR)?.ejecutar(&[
        &NumeroJs(importancia_nueva),
        &NumeroJs(util_nuevo),
        &NumeroJs::from(ahora),
        &NumeroJs::from(id),
    ])?;

    // Informar (sin saltar): la memoria reforzada no es la última palabra de su cadena.
    let cabeza = match supersedida_por {
        Some(_) => Some(cabeza_activa(&t.lectura(), id)?.id),
        None => None,
    };
    Ok(ResultadoMarca {
        id,
        importance: importancia_nueva,
        useful_sum: util_nuevo,
        recall_count: recall,
        ahora,
        cabeza_si_supersedida: cabeza,
    })
}

/// Aplica varias marcas (`markUsedBatch`): una que falle por una regla de dominio no aborta las
/// demás, y los ids marcados ÚTILES (`valor > 0`) juntos dejan su co-recall (señal Hebbiana:
/// co-resultaron útiles en el mismo turno).
///
/// Diferencia de forma con Node, sin efecto observable: Node confirma cada marca por separado y
/// aquí todo el lote va en la transacción del llamador (DA-7: el almacén escribe siempre en una
/// transacción `IMMEDIATE`). Solo se capturan los errores de regla (id o valor inválidos,
/// memoria inexistente), que se producen ANTES de escribir; un fallo de SQLite aborta el lote
/// entero en vez de dejarlo a medias.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite; las marcas con id o valor inválidos o memoria inexistente no
/// abortan: van en el resultado.
pub fn marcar_util_lote(
    t: &mut Transaccion<'_>,
    marcas: &[Marca],
) -> Result<ResultadoLote, ErrorAlmacen> {
    if marcas.is_empty() {
        return Err(ErrorAlmacen::regla(
            "markMemoryUsedBatch: marks debe ser array no vacío",
        ));
    }
    let mut resultados = Vec::new();
    let mut errores = Vec::new();
    let mut utiles = Vec::new();
    for m in marcas {
        match marcar_util(t, m.id, m.valor) {
            Ok(r) => {
                if m.valor > 0.0 {
                    utiles.push(r.id);
                }
                resultados.push(r);
            }
            Err(ErrorAlmacen::Regla { mensaje }) => {
                errores.push(((!m.id.is_nan()).then_some(m.id), mensaje));
            }
            Err(otro) => return Err(otro),
        }
    }
    let ahora = t.lectura().ahora();
    let pares_corecall = if utiles.len() >= 2 {
        registrar_corecall(t, &utiles, ahora)?
    } else {
        0
    };
    Ok(ResultadoLote {
        resultados,
        errores,
        pares_corecall,
    })
}

/// Refresco de Nivel 1: las memorias servidas por un recall o un hook cuentan una exposición
/// (`ScoringPipeline.stageRefresh`). Con `desacoplar_recencia` solo mueve `last_seen_at`; sin
/// ella, `last_recalled_at` (flag heredado). `interaction_richness` se recalcula en la MISMA
/// sentencia que suma la exposición, porque la exposición es su denominador y recalcularla
/// aparte costaría otra escritura por recall. Devuelve las filas tocadas; sin ids no hace nada.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub fn refrescar_por_exposicion(
    t: &mut Transaccion<'_>,
    ids: &[IdMemoria],
    ahora: i64,
    desacoplar_recencia: bool,
) -> Result<u64, ErrorAlmacen> {
    if ids.is_empty() {
        return Ok(0);
    }
    let lista = ids_json(ids)?;
    let sentencia = if desacoplar_recencia {
        REFRESCAR_DESACOPLADO
    } else {
        REFRESCAR_LIGADO
    };
    Ok(t.conexion()
        .preparar(sentencia)?
        .ejecutar(&[&NumeroJs::from(ahora), &lista])?)
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_riqueza_de_un_spark_nuevo_es_la_mitad_y_sigue_la_formula() {
        assert_eq!(riqueza_interaccion(0.0, 0.0), 0.5);
        // 1 marca y 0 exposiciones: tasa 1/5 = 0,2.
        assert_eq!(riqueza_interaccion(1.0, 0.0), 0.5 + 0.5 * 0.2);
        // Se recorta en [-1, 1]: 50 marcas sobre 0 exposiciones.
        assert_eq!(riqueza_interaccion(50.0, 0.0), 1.0);
        assert_eq!(riqueza_interaccion(-50.0, 0.0), 0.0);
        // Las exposiciones diluyen; las negativas no existen; lo no finito cuenta 0.
        assert_eq!(riqueza_interaccion(5.0, 5.0), 0.75);
        assert_eq!(
            riqueza_interaccion(1.0, -9.0),
            riqueza_interaccion(1.0, 0.0)
        );
        assert_eq!(riqueza_interaccion(f64::NAN, 3.0), 0.5);
        assert_eq!(riqueza_interaccion(1.0, f64::INFINITY), 0.5 + 0.5 * 0.2);
    }

    #[test]
    fn la_funcion_sql_trata_null_texto_y_aridad() {
        let v = |a: &[ValorSql<'_>]| riqueza_sql(a);
        assert_eq!(v(&[ValorSql::Nulo, ValorSql::Nulo]), Ok(Valor::Real(0.5)));
        assert_eq!(
            v(&[ValorSql::Entero(5), ValorSql::Real(5.0)]),
            Ok(Valor::Real(0.75))
        );
        assert_eq!(
            v(&[ValorSql::Texto("no numérico"), ValorSql::Entero(0)]),
            Ok(Valor::Real(0.5))
        );
        assert!(v(&[ValorSql::Nulo]).is_err());
    }
}
