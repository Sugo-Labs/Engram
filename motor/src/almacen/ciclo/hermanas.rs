//! Enlace de hermanas (`related_to`): dos memorias relacionadas pero distintas
//! (`Lifecycle.linkSiblings`, `Lifecycle.js:267`).
//!
//! Qué cambia frente a Node (catálogo DA de la especificación §9.2):
//! - DA-2: sin similitud explícita, Node la calcula con el producto escalar de los vectores leídos
//!   con `vec_to_json`, que escribe cada componente con 6 decimales (`%f`); aquí se usan los `f32`
//!   exactos que guarda el almacén. La diferencia llega a 1e-6 y se escribe en
//!   `memory_sibling_edges.similarity`.
//!
//! Puerta pública: [`enlazar_hermanas`] y [`ResultadoHermanas`].

use crate::almacen::id::IdMemoria;
use crate::almacen::sqlite::NumeroJs;
use crate::almacen::transaccion::Transaccion;
use crate::almacen::Espacio;
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Valor as Json};

/// `linkSiblings`, upsert idempotente por la PK (`Lifecycle.js:289-295`). Al repetir el enlace se
/// actualizan la similitud y el origen; `created_at` queda el de la primera vez.
const ENLAZAR: &str = "INSERT INTO memory_sibling_edges (memory_id_a, memory_id_b, similarity, origin, created_at) VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(memory_id_a, memory_id_b) DO UPDATE SET similarity = excluded.similarity, origin = excluded.origin";

/// Texto de Node para cualquier par de ids que no sea de dos enteros positivos distintos.
const MENSAJE_IDS_INVALIDOS: &str =
    "linkSiblingMemories: se requieren dos ids enteros positivos distintos";

/// Origen por defecto del enlace (`Lifecycle.js:288`).
const ORIGEN_POR_DEFECTO: &str = "remember_related";

/// Lo que devolvía `linkSiblings`.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultadoHermanas {
    /// El id menor.
    pub id_a: IdMemoria,
    /// El id mayor.
    pub id_b: IdMemoria,
    /// La similitud guardada (`None` si no se dio y falta algún vector).
    pub similitud: Option<f64>,
    /// El origen guardado.
    pub origen: String,
}

impl ResultadoHermanas {
    /// La forma JSON de Node.
    pub fn a_json(&self) -> Json {
        objeto([
            ("memory_id_a", self.id_a.a_json()),
            ("memory_id_b", self.id_b.a_json()),
            (
                "similarity",
                self.similitud.map_or(Json::Nulo, Json::Numero),
            ),
            ("origin", Json::Texto(self.origen.clone())),
        ])
    }
}

/// Enlaza dos memorias como hermanas, con el par ordenado `(menor, mayor)` que exige el `CHECK` de
/// la tabla. Upsert idempotente. Sin `similitud`, la calcula con el producto escalar de los dos
/// vectores de trigger (que están normalizados, así que es su coseno) y queda `None` si a alguna
/// le falta (Node lo atrapa con un `try/catch` vacío). El producto y la suma se hacen en `f64`,
/// en orden secuencial, como JavaScript. Sin `origen`, `remember_related`.
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si algún id no es un entero positivo o los dos son iguales, o si falla
/// la lectura de vectores o la escritura en SQLite.
pub fn enlazar_hermanas(
    t: &mut Transaccion<'_>,
    id_a: f64,
    id_b: f64,
    similitud: Option<f64>,
    origen: Option<&str>,
) -> Result<ResultadoHermanas, ErrorAlmacen> {
    // Node ordena con `Math.min`/`Math.max` y rechaza `a < 1 || a === b`: con el menor ya ≥ 1 el
    // mayor también lo es, así que «dos enteros ≥ 1 y distintos» es exactamente esa comprobación
    // (el mensaje es único para cualquier fallo, también para un no entero).
    let (Ok(x), Ok(y)) = (IdMemoria::desde_js(id_a), IdMemoria::desde_js(id_b)) else {
        return Err(ErrorAlmacen::regla(MENSAJE_IDS_INVALIDOS));
    };
    if x == y {
        return Err(ErrorAlmacen::regla(MENSAJE_IDS_INVALIDOS));
    }
    let (a_id, b_id) = (x.min(y), x.max(y));
    let similitud = match similitud {
        Some(s) => Some(s),
        None => {
            let l = t.lectura();
            match (
                l.vector(Espacio::Trigger, a_id),
                l.vector(Espacio::Trigger, b_id),
            ) {
                // `dot += x[i] * y[i]` en doble precisión, con el `f32` exacto de cada componente.
                (Some(x), Some(y)) => Some(
                    x.iter()
                        .zip(&y)
                        .fold(0.0_f64, |dot, (p, q)| dot + f64::from(*p) * f64::from(*q)),
                ),
                _ => None,
            }
        }
    };
    let origen = origen.unwrap_or(ORIGEN_POR_DEFECTO);
    let ahora = t.lectura().ahora();
    t.conexion().preparar(ENLAZAR)?.ejecutar(&[
        &NumeroJs::from(a_id),
        &NumeroJs::from(b_id),
        &similitud,
        &origen,
        &NumeroJs::from(ahora),
    ])?;
    Ok(ResultadoHermanas {
        id_a: a_id,
        id_b: b_id,
        similitud,
        origen: origen.to_owned(),
    })
}
