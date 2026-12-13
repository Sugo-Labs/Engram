//! Cadenas de supersesión: reconstruirlas como índice de punteros (`Lifecycle.getChain`,
//! `Lifecycle.js:159`), sus predecesoras transitivas (`getPredecessorIds`, `Lifecycle.js:232`), el
//! camino de borrado seguro (`getCascadeIds`, `Lifecycle.js:255`) y el borrado en cascada.
//!
//! Qué cambia frente a Node (catálogo DA de la especificación §9.2):
//! - DA-4 (F-2): `handleForget` borra el árbol con un bucle de `deleteMemory`, cada uno en su
//!   propia transacción (`engram-app.js:856-858`, y lo mismo por REST): un fallo a mitad dejaba el
//!   árbol medio borrado. [`borrar_arbol`] los borra todos en un punto de guardado de la
//!   transacción del llamador: o el árbol entero o nada.
//!
//! Puerta pública: [`cadena`], [`Cadena`], [`EslabonCadena`], [`predecesoras`], [`ids_de_cascada`]
//! y [`borrar_arbol`].

use std::collections::HashSet;

use super::supersesion::cabeza_activa;
use crate::almacen::id::IdMemoria;
use crate::almacen::memorias::borrar;
use crate::almacen::modelo::{definir_fila, CampoFila};
use crate::almacen::sqlite::NumeroJs;
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::compat_js::{cortar_utf16, iso_desde_ms, longitud_utf16};
use crate::error::ErrorAlmacen;
use crate::json::{objeto, Valor as Json};

/// `getChain`, un eslabón por id (`Lifecycle.js:161`).
const ESLABON_POR_ID: &str =
    "SELECT id, trigger, superseded_by, superseded_at, supersede_reason FROM memories WHERE id = ?1";
/// `getChain`, el eslabón anterior: el que fue supersedido POR este (`Lifecycle.js:162`). Sin
/// `ORDER BY`: con varias predecesoras, `get()` devuelve la primera que da el índice.
const ESLABON_POR_SUCESOR: &str = "SELECT id, trigger, superseded_by, superseded_at, supersede_reason FROM memories WHERE superseded_by = ?1";
/// `getPredecessorIds` (`Lifecycle.js:233-240`): clausura hacia atrás con su profundidad. El orden
/// `depth DESC, id ASC` deja los eslabones más lejanos primero, el único orden de borrado seguro
/// frente a la clave ajena `superseded_by` (cada fila referencia a una de menor profundidad).
const PREDECESORAS: &str = "WITH RECURSIVE preds(id, depth) AS (SELECT id, 1 FROM memories WHERE superseded_by = ?1 UNION SELECT m.id, p.depth + 1 FROM memories m JOIN preds p ON m.superseded_by = p.id) SELECT id FROM preds ORDER BY depth DESC, id ASC";
/// `stageSupersedeChain`, ¿la supersedió otra? (`ScoringPipeline.js:423`).
const TIENE_PREDECESORA: &str = "SELECT 1 FROM memories WHERE superseded_by = ?1 LIMIT 1";
/// `getCascadeIds`, ¿existe? (`Lifecycle.js:256`).
const EXISTE: &str = "SELECT 1 FROM memories WHERE id = ?1";

/// Longitud máxima del trigger en la vista de cadena (`TRIG_LABEL`, `Lifecycle.js:18`).
const ETIQUETA_TRIGGER: usize = 100;
/// Tope de saltos de cada recorrido (`Lifecycle.js:174` y `:185`).
const SALTOS_MAXIMOS: usize = 1000;

definir_fila! {
    solo_lectura
    /// Un eslabón tal como lo lee `getChain`.
    NodoCadena {
        id: IdMemoria = "id",
        trigger: String = "trigger",
        superseded_by: Option<IdMemoria> = "superseded_by",
        superseded_at: Option<i64> = "superseded_at",
        supersede_reason: Option<String> = "supersede_reason",
    }
}

/// `labelTrigger`: recorta a 100 unidades UTF-16 y añade `…` (D-6 de `compat_js::utf16`: nunca se
/// parte una pareja de sustitutos).
fn etiquetar(trigger: &str) -> String {
    if longitud_utf16(trigger) > ETIQUETA_TRIGGER {
        format!("{}…", cortar_utf16(trigger, 0, ETIQUETA_TRIGGER))
    } else {
        trigger.to_owned()
    }
}

/// Un eslabón de la cadena ya presentado.
#[derive(Debug, Clone, PartialEq)]
pub struct EslabonCadena {
    /// Identificador de la memoria del eslabón.
    pub id: IdMemoria,
    /// Trigger recortado (`labelTrigger`).
    pub trigger: String,
    /// Memoria que la sustituyó; `None` en la cabeza.
    pub superseded_by: Option<IdMemoria>,
    /// Instante (ms epoch) de la supersesión; `None` en la cabeza.
    pub superseded_at: Option<i64>,
    /// Motivo anotado al supersedir; `None` si no se dio.
    pub supersede_reason: Option<String>,
    /// Es la cabeza (no está supersedido).
    pub es_cabeza: bool,
    /// Es la memoria por la que se preguntó.
    pub es_la_pedida: bool,
}

impl EslabonCadena {
    fn a_json(&self) -> Json {
        // `n.superseded_at ? ... : null`: un 0 también es «falso» en JavaScript.
        let iso = self
            .superseded_at
            .filter(|ms| *ms != 0)
            .map_or(Json::Nulo, |ms| Json::Texto(iso_desde_ms(ms)));
        let num = |n: Option<i64>| n.map_or(Json::Nulo, |n| Json::Numero(n as f64));
        let id_opc = |n: Option<IdMemoria>| n.map_or(Json::Nulo, IdMemoria::a_json);
        objeto([
            ("id", self.id.a_json()),
            ("trigger", Json::Texto(self.trigger.clone())),
            ("superseded_by", id_opc(self.superseded_by)),
            ("superseded_at", num(self.superseded_at)),
            ("superseded_at_iso", iso),
            (
                "supersede_reason",
                self.supersede_reason
                    .clone()
                    .map_or(Json::Nulo, Json::Texto),
            ),
            ("is_head", Json::Booleano(self.es_cabeza)),
            ("is_match", Json::Booleano(self.es_la_pedida)),
        ])
    }
}

/// La cadena completa de una memoria, de la raíz a la cabeza.
#[derive(Debug, Clone, PartialEq)]
pub struct Cadena {
    /// Memoria por la que se preguntó.
    pub id_pedido: IdMemoria,
    /// Primer eslabón: la memoria que no sustituye a ninguna.
    pub id_raiz: IdMemoria,
    /// Último eslabón: la vigente.
    pub id_cabeza: IdMemoria,
    /// Trigger de la cabeza; `None` si su fila ya no existe.
    pub trigger_cabeza: Option<String>,
    /// La memoria pedida está supersedida.
    pub supersedida: bool,
    /// Eslabones anteriores a la pedida.
    pub posicion: usize,
    /// Eslabones en orden, de la raíz a la cabeza.
    pub eslabones: Vec<EslabonCadena>,
}

impl Cadena {
    /// La forma JSON de Node (`start_id`, `root_id`, `head_id`, `head_trigger`, `is_superseded`,
    /// `position`, `length`, `chain`).
    pub fn a_json(&self) -> Json {
        objeto([
            ("start_id", self.id_pedido.a_json()),
            ("root_id", self.id_raiz.a_json()),
            ("head_id", self.id_cabeza.a_json()),
            (
                "head_trigger",
                self.trigger_cabeza.clone().map_or(Json::Nulo, Json::Texto),
            ),
            ("is_superseded", Json::Booleano(self.supersedida)),
            ("position", Json::Numero(self.posicion as f64)),
            ("length", Json::Numero(self.eslabones.len() as f64)),
            (
                "chain",
                Json::Lista(self.eslabones.iter().map(EslabonCadena::a_json).collect()),
            ),
        ])
    }
}

/// Reconstruye la cadena de supersesión completa (hacia atrás y hacia delante) como índice de
/// punteros ligeros (trigger recortado, sin la lección), ordenada de la raíz a la cabeza
/// (`Lifecycle.getChain`). Un id inexistente da una cadena vacía.
///
/// Hacia atrás sigue UNA sola predecesora por eslabón (la primera que devuelve el índice): con una
/// fusión se pierde las ramas hermanas, y por eso el borrado usa [`predecesoras`].
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite o la cadena resulta sin eslabones.
pub fn cadena(l: &Lectura<'_>, id: IdMemoria) -> Result<Cadena, ErrorAlmacen> {
    let c = l.conexion();
    let por_id = |i: IdMemoria| -> Result<Option<NodoCadena>, ErrorAlmacen> {
        Ok(c.preparar(ESLABON_POR_ID)?
            .una(&[&NumeroJs::from(i)], NodoCadena::de_fila)?)
    };
    let Some(inicio) = por_id(id)? else {
        return Ok(Cadena {
            id_pedido: id,
            id_raiz: id,
            id_cabeza: id,
            trigger_cabeza: None,
            supersedida: false,
            posicion: 0,
            eslabones: Vec::new(),
        });
    };

    // Hacia atrás: quién fue supersedido POR el nodo actual.
    let mut vistos: HashSet<IdMemoria> = HashSet::from([inicio.id]);
    let mut atras: Vec<NodoCadena> = Vec::new();
    let mut actual = inicio.id;
    for _ in 0..SALTOS_MAXIMOS {
        let previo = c
            .preparar(ESLABON_POR_SUCESOR)?
            .una(&[&NumeroJs::from(actual)], NodoCadena::de_fila)?;
        let Some(previo) = previo else { break };
        if !vistos.insert(previo.id) {
            break;
        }
        actual = previo.id;
        atras.push(previo);
    }
    atras.reverse(); // `unshift` en Node: el más lejano primero

    // Hacia delante: a quién supersede cada nodo.
    let mut adelante: Vec<NodoCadena> = Vec::new();
    let mut siguiente = inicio.superseded_by;
    for _ in 0..SALTOS_MAXIMOS {
        let Some(sig_id) = siguiente else { break };
        let Some(nodo) = por_id(sig_id)? else { break };
        if !vistos.insert(nodo.id) {
            break;
        }
        siguiente = nodo.superseded_by;
        adelante.push(nodo);
    }

    let posicion = atras.len();
    let supersedida = inicio.superseded_by.is_some();
    let ordenados: Vec<NodoCadena> = atras
        .into_iter()
        .chain(std::iter::once(inicio.clone()))
        .chain(adelante)
        .collect();
    let (primero, ultimo) = match (ordenados.first(), ordenados.last()) {
        (Some(p), Some(u)) => (p.id, u),
        // Inalcanzable: la lista contiene al menos el nodo de partida.
        _ => return Err(ErrorAlmacen::regla("getChain: cadena sin eslabones")),
    };
    let (id_cabeza, trigger_cabeza) = (ultimo.id, etiquetar(&ultimo.trigger));
    let eslabones = ordenados
        .iter()
        .map(|n| EslabonCadena {
            id: n.id,
            trigger: etiquetar(&n.trigger),
            superseded_by: n.superseded_by,
            superseded_at: n.superseded_at,
            supersede_reason: n.supersede_reason.clone(),
            es_cabeza: n.superseded_by.is_none(),
            es_la_pedida: n.id == inicio.id,
        })
        .collect();
    Ok(Cadena {
        id_pedido: inicio.id,
        id_raiz: primero,
        id_cabeza,
        trigger_cabeza: Some(trigger_cabeza),
        supersedida,
        posicion,
        eslabones,
    })
}

/// TODAS las predecesoras transitivas de `id` (`Lifecycle.getPredecessorIds`): las memorias que,
/// directa o indirectamente, quedaron supersedidas POR ella. La relación `superseded_by` es N a 1
/// (varias pueden haber sido sustituidas por la misma sucesora: una fusión), así que hacia atrás es
/// un árbol y la CTE recursiva recoge las ramas hermanas que [`cadena`] se pierde. Orden FK-seguro
/// de borrado: los más profundos primero.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la consulta recursiva en SQLite.
pub fn predecesoras(l: &Lectura<'_>, id: IdMemoria) -> Result<Vec<IdMemoria>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(PREDECESORAS)?
        .filas(&[&NumeroJs::from(id)], |f| IdMemoria::leer(f, 0))?)
}

/// ¿Hay alguna memoria supersedida POR `id`? Con `superseded_by` no nulo, dice si `id` participa en
/// una cadena (la etapa de cadenas del recall solo reconstruye la de quien participa).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn tiene_predecesora(l: &Lectura<'_>, id: IdMemoria) -> Result<bool, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(TIENE_PREDECESORA)?
        .una(&[&NumeroJs::from(id)], |_| Ok(()))?
        .is_some())
}

/// Camino de borrado seguro COMPLETO para retirar `id` y todo lo que la clave ajena
/// `memories.superseded_by` (sin acción) obliga a arrastrar (`Lifecycle.getCascadeIds`): sube a la
/// cabeza última de la cadena (lineal y correcto hacia delante) y devuelve las predecesoras de esa
/// cabeza y, al final, la cabeza. Así un eslabón INTERMEDIO también arrastra el árbol entero
/// colgado de la cabeza: borrar media rama dejaría filas apuntando a una cabeza ya borrada. Vacío si
/// `id` no existe.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn ids_de_cascada(l: &Lectura<'_>, id: IdMemoria) -> Result<Vec<IdMemoria>, ErrorAlmacen> {
    let existe = l
        .conexion()
        .preparar(EXISTE)?
        .una(&[&NumeroJs::from(id)], |_| Ok(()))?
        .is_some();
    if !existe {
        return Ok(Vec::new());
    }
    let cabeza = cabeza_activa(l, id)?.id;
    let mut ids = predecesoras(l, cabeza)?;
    ids.push(cabeza);
    Ok(ids)
}

/// Borra el árbol entero de `id` (el `forget` en cascada) en el orden seguro de
/// [`ids_de_cascada`] y devuelve los ids borrados, en ese orden. Todo en un punto de guardado
/// (DA-4, F-2): si un borrado falla, ninguno queda hecho. Cada uno pasa por `memorias::borrar`,
/// el único camino de borrado, que además anota la baja de sus vectores en el índice.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura de los ids o el borrado de alguno; el punto de guardado
/// deja entonces el árbol intacto.
pub fn borrar_arbol(
    t: &mut Transaccion<'_>,
    id: IdMemoria,
) -> Result<Vec<IdMemoria>, ErrorAlmacen> {
    let ids = ids_de_cascada(&t.lectura(), id)?;
    t.anidada(|t| {
        for borrado in &ids {
            borrar(t, *borrado)?;
        }
        Ok(ids.clone())
    })
}
