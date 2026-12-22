//! Colmena en el almacén: la traza de consultas federadas servidas (`hive_serves`,
//! `hive-serves.js`) y el cambio de visibilidad de los Sparks (`hive-share.setVisibility`). El
//! recuento de Sparks compartidos vive en `estadisticas` (`conteo_de_compartidas`), con el resto
//! de agregados del corpus.
//!
//! `hive_serves` no lleva clave ajena a `memories` a propósito: la traza debe SOBREVIVIR a que el
//! Spark origen se borre o se supersida (auditoría histórica), y por eso la actividad une con
//! `LEFT JOIN`. El registro es best-effort en el llamador (un fallo al registrar jamás rompe la
//! entrega P2P): aquí devuelve su error como cualquier otra operación y decide quien llama.
//!
//! Identidad del receptor (decisión de la mesa colmena-trazabilidad): `to_owner` es la identidad
//! VERIFICADA del carnet del peer, o NULL en el modo legado v0 (el respondedor no conoce quién
//! pregunta y no inventa un dueño que no puede atestiguar); `to_peer` es el id que asignó el
//! bróker y se guarda siempre.
//!
//! Los ids de las listas viajan como JSON a `json_each` (§3.5): una sentencia para cualquier
//! tamaño, sin construir SQL.
//!
//! Puerta pública: [`registrar_entregas`], [`contar_entregas`], [`contar_entregas_de`],
//! [`listar_entregas`], [`actividad`], [`fijar_visibilidad`], [`fijar_visibilidad_js`],
//! [`compartidos_que_sustituyen_a_uno_privado`], [`ya_es_local`] y los tipos de salida. Dentro del
//! almacén, `heredar_privacidad` es la única regla de qué pasa con «privado» cuando una memoria
//! sale de otra.

use std::collections::BTreeMap;

use super::id::IdMemoria;
use super::memorias::{hash_de_contenido, por_hash};
use super::modelo::{ids_json, CampoFila};
use super::recuperacion::{sql_compartible, sql_visible};
use super::sqlite::NumeroJs;
use super::transaccion::{Lectura, Transaccion};
use crate::error::ErrorAlmacen;
use crate::json::{numero_a_texto, objeto, Valor as Json};

/// Cuántos caracteres del trigger se muestran en el resumen de actividad (`hive-serves.js:34`):
/// evita inflar la interfaz.
const VISTA_PREVIA_DEL_TRIGGER: f64 = 80.0;
/// Entregas recientes por defecto (`hiveActivity`, `limit = 20`).
const ENTREGAS_POR_DEFECTO: i64 = 20;

/// `registrarServes` (`hive-serves.js:55`): una fila por Spark servido.
const REGISTRAR: &str = "INSERT INTO hive_serves (spark_id, ask_id, to_owner, to_peer, served_at) VALUES (?1, ?2, ?3, ?4, ?5)";
/// `contarServes` (`hive-serves.js:73`).
const CONTAR: &str = "SELECT COUNT(*) FROM hive_serves WHERE spark_id = ?1";
/// `contarServesBatch` (`hive-serves.js:91`): solo los ids con al menos una entrega.
const CONTAR_LOTE: &str = "SELECT spark_id, COUNT(*) FROM hive_serves WHERE spark_id IN (SELECT value FROM json_each(?1)) GROUP BY spark_id";
/// Desempate `id ASC` en los dos listados por `served_at` (ver `memorias.rs`).
/// `listarServes` (`hive-serves.js:106`).
const LISTAR: &str = "SELECT ask_id, to_owner, to_peer, served_at FROM hive_serves WHERE spark_id = ?1 ORDER BY served_at DESC, id ASC";
/// `hiveActivity` (`hive-serves.js:122` y `:126`).
const TOTALES: &str = "SELECT COUNT(*), COUNT(DISTINCT spark_id) FROM hive_serves";
const ULTIMAS: &str = "SELECT s.spark_id, s.to_owner, s.served_at, SUBSTR(m.trigger, 1, ?1) AS trigger FROM hive_serves s LEFT JOIN memories m ON m.id = s.spark_id ORDER BY s.served_at DESC, s.id ASC LIMIT ?2";
/// `setVisibility` (`hive-share.js:60`). Solo Sparks de verdad (`type = 'memory'`; el COALESCE
/// cubre las bases previas a la columna). NO toca `updated_at` a propósito: compartir no es una
/// edición de contenido y no debe reordenar el listado por recencia.
const FIJAR_VISIBILIDAD: &str = "UPDATE memories SET visibility = ?1 WHERE id IN (SELECT value FROM json_each(?2)) AND COALESCE(type,'memory') = 'memory'";

/// Un Spark que su dueño tiene oculto (o cuya visibilidad no se entiende).
macro_rules! sql_privado {
    () => {
        concat!(
            "COALESCE(type,'memory') = 'memory' AND NOT (",
            sql_visible!(),
            ")"
        )
    };
}

/// Oculta la memoria `?2` y todas sus sucesoras si `?1` es privada. Alcanza a las sucesoras porque
/// la sustituta puede estar ya sustituida, y la que se sirve es la última de la cadena.
const HEREDAR: &str = concat!(
    "UPDATE memories SET visibility = 'private' WHERE COALESCE(type,'memory') = 'memory' AND ",
    sql_visible!(),
    " AND id IN (WITH RECURSIVE cadena(id) AS (SELECT ?2 UNION SELECT m.superseded_by FROM memories m JOIN cadena c ON m.id = c.id WHERE m.superseded_by IS NOT NULL) SELECT id FROM cadena) AND EXISTS (SELECT 1 FROM memories WHERE id = ?1 AND ",
    sql_privado!(),
    ")"
);

/// Los Sparks que se sirven y tienen algún antecesor privado, por cualquier número de saltos.
const COMPARTIDOS_SOBRE_PRIVADO: &str = concat!(
    "WITH RECURSIVE sucesoras(id) AS (SELECT superseded_by FROM memories WHERE superseded_by IS NOT NULL AND ",
    sql_privado!(),
    " UNION SELECT m.superseded_by FROM memories m JOIN sucesoras s ON m.id = s.id WHERE m.superseded_by IS NOT NULL) SELECT id FROM memories WHERE id IN (SELECT id FROM sucesoras) AND ",
    sql_compartible!(),
    " ORDER BY id"
);

/// Registra una entrega federada: una fila por cada Spark servido. Quien traduce desde JSON
/// descarta antes los ids que no sean enteros positivos (`Number.isInteger(id) && id > 0`): el
/// tipo ya no deja pasar otros. Todo el lote o nada: una entrega es un acto atómico. Devuelve
/// cuántas filas entraron.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la inserción en SQLite; la entrega no queda a medias.
pub fn registrar_entregas(
    t: &mut Transaccion<'_>,
    ids: &[IdMemoria],
    ask_id: Option<&str>,
    to_owner: Option<&str>,
    to_peer: Option<&str>,
    servido_en: i64,
) -> Result<u64, ErrorAlmacen> {
    if ids.is_empty() {
        return Ok(0);
    }
    t.anidada(|t| {
        let c = t.conexion();
        for id in ids {
            c.preparar(REGISTRAR)?.ejecutar(&[
                &NumeroJs::from(*id),
                &ask_id,
                &to_owner,
                &to_peer,
                &NumeroJs::from(servido_en),
            ])?;
        }
        Ok(ids.len() as u64)
    })
}

/// Cuántas veces se ha servido a la colmena un Spark concreto.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn contar_entregas(l: &Lectura<'_>, spark_id: IdMemoria) -> Result<i64, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(CONTAR)?
        .una(&[&NumeroJs::from(spark_id)], |f| f.entero(0))?
        .unwrap_or(0))
}

/// Entregas de un CONJUNTO de Sparks en una sola consulta (el listado paginado de la extensión,
/// que evita N subconsultas). Solo trae los ids con al menos una; los ausentes valen 0 y los
/// resuelve el llamador. Mapa ordenado por id: Node devuelve un `Map` en el orden de las filas,
/// que nadie recorre (solo se consulta por id).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn contar_entregas_de(
    l: &Lectura<'_>,
    spark_ids: &[IdMemoria],
) -> Result<BTreeMap<IdMemoria, i64>, ErrorAlmacen> {
    if spark_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let filas = l
        .conexion()
        .preparar(CONTAR_LOTE)?
        .filas(&[&ids_json(spark_ids)?], |f| {
            Ok((IdMemoria::leer(f, 0)?, f.entero(1)?))
        })?;
    Ok(filas.into_iter().collect())
}

/// Una entrega del historial de un Spark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entrega {
    /// Pregunta federada que provocó la entrega; `None` si no se registró.
    pub ask_id: Option<String>,
    /// Identidad verificada del receptor; `None` en el modo legado, que no puede atestiguarla.
    pub to_owner: Option<String>,
    /// Identificador que asignó el bróker al receptor; se guarda siempre.
    pub to_peer: Option<String>,
    /// Instante de la entrega (ms epoch).
    pub served_at: i64,
}

impl Entrega {
    /// La forma JSON de Node.
    pub fn a_json(&self) -> Json {
        let texto = |t: &Option<String>| t.clone().map_or(Json::Nulo, Json::Texto);
        objeto([
            ("ask_id", texto(&self.ask_id)),
            ("to_owner", texto(&self.to_owner)),
            ("to_peer", texto(&self.to_peer)),
            ("served_at", Json::Numero(self.served_at as f64)),
        ])
    }
}

/// Historial de entregas federadas de un Spark, la más reciente primero.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn listar_entregas(l: &Lectura<'_>, spark_id: IdMemoria) -> Result<Vec<Entrega>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(LISTAR)?
        .filas(&[&NumeroJs::from(spark_id)], |f| {
            Ok(Entrega {
                ask_id: f.opcional(0, |f, i| f.texto(i).map(str::to_owned))?,
                to_owner: f.opcional(1, |f, i| f.texto(i).map(str::to_owned))?,
                to_peer: f.opcional(2, |f, i| f.texto(i).map(str::to_owned))?,
                served_at: f.entero(3)?,
            })
        })?)
}

/// Una entrega reciente de la actividad, con el trigger (recortado) del Spark servido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntregaReciente {
    /// Spark servido.
    pub spark_id: IdMemoria,
    /// Identidad verificada del receptor; `None` en el modo legado.
    pub to_owner: Option<String>,
    /// Instante de la entrega (ms epoch).
    pub served_at: i64,
    /// `None` si el Spark ya no existe (la traza lo sobrevive).
    pub trigger: Option<String>,
}

/// Resumen de ACTIVIDAD federada del corpus para el nodo «Colmena» de la extensión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActividadColmena {
    /// Entregas totales registradas.
    pub total_serves: i64,
    /// Sparks distintos que se han servido alguna vez.
    pub sparks_servidos: i64,
    /// Las entregas más recientes, de la más nueva a la más vieja.
    pub ultimas: Vec<EntregaReciente>,
}

impl ActividadColmena {
    /// La forma JSON de Node.
    pub fn a_json(&self) -> Json {
        let texto = |t: &Option<String>| t.clone().map_or(Json::Nulo, Json::Texto);
        let ultimas = self
            .ultimas
            .iter()
            .map(|u| {
                objeto([
                    ("spark_id", u.spark_id.a_json()),
                    ("to_owner", texto(&u.to_owner)),
                    ("served_at", Json::Numero(u.served_at as f64)),
                    ("trigger", texto(&u.trigger)),
                ])
            })
            .collect();
        objeto([
            ("total_serves", Json::Numero(self.total_serves as f64)),
            ("sparks_servidos", Json::Numero(self.sparks_servidos as f64)),
            ("ultimas", Json::Lista(ultimas)),
        ])
    }
}

/// Actividad federada: totales y las `limite` entregas más recientes (por defecto 20; un valor no
/// positivo vuelve al por defecto).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn actividad(l: &Lectura<'_>, limite: Option<i64>) -> Result<ActividadColmena, ErrorAlmacen> {
    let c = l.conexion();
    let limite = limite.filter(|n| *n > 0).unwrap_or(ENTREGAS_POR_DEFECTO);
    let (total_serves, sparks_servidos) = c
        .preparar(TOTALES)?
        .una(&[], |f| Ok((f.entero(0)?, f.entero(1)?)))?
        .unwrap_or((0, 0));
    let ultimas = c.preparar(ULTIMAS)?.filas(
        &[&NumeroJs(VISTA_PREVIA_DEL_TRIGGER), &NumeroJs::from(limite)],
        |f| {
            Ok(EntregaReciente {
                spark_id: IdMemoria::leer(f, 0)?,
                to_owner: f.opcional(1, |f, i| f.texto(i).map(str::to_owned))?,
                served_at: f.entero(2)?,
                trigger: f.opcional(3, |f, i| f.texto(i).map(str::to_owned))?,
            })
        },
    )?;
    Ok(ActividadColmena {
        total_serves,
        sparks_servidos,
        ultimas,
    })
}

/// Lo que devolvía `setVisibility`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CambioDeVisibilidad {
    /// Filas realmente actualizadas.
    pub changes: u64,
    /// Ids pedidos. Las que no casen (inexistentes o de otro tipo, p. ej. una preferencia) no se
    /// tocan en silencio y se reflejan en `changes < requested`.
    pub requested: usize,
}

impl CambioDeVisibilidad {
    /// La forma JSON de Node.
    pub fn a_json(&self) -> Json {
        objeto([
            ("changes", Json::Numero(self.changes as f64)),
            ("requested", Json::Numero(self.requested as f64)),
        ])
    }
}

/// Cambia la visibilidad de un conjunto de Sparks: `team` comparte y `private` retira.
///
/// Valida de forma fail-closed antes de escribir: `visibilidad` debe ser una de las dos
/// permitidas (`public` queda fuera: es futuro) e `ids` una lista no vacía de enteros positivos.
/// Los ids son `f64` porque llegan de JSON y la validación (`Number.isInteger`) es parte del
/// contrato; los textos de error son los de Node.
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si la visibilidad no es `team` ni `private`, si `ids` está vacía o
/// trae un valor que no es entero positivo; también si falla la escritura en SQLite.
pub fn fijar_visibilidad(
    t: &mut Transaccion<'_>,
    ids: &[f64],
    visibilidad: &str,
) -> Result<CambioDeVisibilidad, ErrorAlmacen> {
    exigir_destino(visibilidad)?;
    exigir_ids(ids.len())?;
    let mut validos = Vec::with_capacity(ids.len());
    for id in ids {
        let Ok(valido) = IdMemoria::desde_js(*id) else {
            return Err(id_invalido(&numero_a_texto(*id)));
        };
        validos.push(valido);
    }
    aplicar_visibilidad(t, &validos, visibilidad)
}

/// [`fijar_visibilidad`] para ids que llegan SIN tipar desde JSON (`admin.share` del demonio): un
/// elemento que no sea número entero positivo (un texto `"5"`, un `null`) lo rechaza con el
/// mismo mensaje que Node, que lo interpola con `${id}` (`a_cadena_js`). Por qué aquí y no en el
/// demonio: la validación fail-closed y sus textos son de `setVisibility`, un solo dueño; un
/// `visibilidad` que no era texto lo pasa el llamador como `""` (el mensaje no lo cita).
///
/// # Errors
///
/// Los mismos que [`fijar_visibilidad`]; además rechaza cualquier elemento de `ids` que no sea un
/// número entero positivo.
pub fn fijar_visibilidad_js(
    t: &mut Transaccion<'_>,
    ids: &[Json],
    visibilidad: &str,
) -> Result<CambioDeVisibilidad, ErrorAlmacen> {
    exigir_destino(visibilidad)?;
    exigir_ids(ids.len())?;
    let mut validos = Vec::with_capacity(ids.len());
    for id in ids {
        let valido = match id {
            Json::Numero(n) => IdMemoria::desde_js(*n).ok(),
            _ => None,
        };
        let Some(valido) = valido else {
            return Err(id_invalido(&crate::compat_js::a_cadena_js(id)));
        };
        validos.push(valido);
    }
    aplicar_visibilidad(t, &validos, visibilidad)
}

/// `VISIBILITIES.has(visibility)`: solo `team` y `private` (`public` es futuro).
fn exigir_destino(visibilidad: &str) -> Result<(), ErrorAlmacen> {
    if visibilidad == "team" || visibilidad == "private" {
        return Ok(());
    }
    Err(ErrorAlmacen::regla(
        "visibility debe ser 'team' (compartir) o 'private' (retirar)",
    ))
}

/// `ids` no vacío (se comprueba tras el destino, como Node, para que con dos errores salga el mismo).
fn exigir_ids(cuantos: usize) -> Result<(), ErrorAlmacen> {
    if cuantos > 0 {
        return Ok(());
    }
    Err(ErrorAlmacen::regla(
        "ids debe ser un array no vacío de identificadores de Spark",
    ))
}

/// Error de un identificador que no es entero positivo; `texto` es cómo lo escribiría JavaScript.
fn id_invalido(texto: &str) -> ErrorAlmacen {
    ErrorAlmacen::regla(format!(
        "ids contiene un identificador inválido ({texto}): deben ser enteros positivos"
    ))
}

/// El UPDATE de [`FIJAR_VISIBILIDAD`] sobre ids ya validados.
fn aplicar_visibilidad(
    t: &mut Transaccion<'_>,
    validos: &[IdMemoria],
    visibilidad: &str,
) -> Result<CambioDeVisibilidad, ErrorAlmacen> {
    let changes = t
        .conexion()
        .preparar(FIJAR_VISIBILIDAD)?
        .ejecutar(&[&visibilidad, &ids_json(validos)?])?;
    Ok(CambioDeVisibilidad {
        changes,
        requested: validos.len(),
    })
}

/// «Privado» se hereda: si `origen` está oculto, `derivada` (y las que ya la sustituyan) también.
/// Devuelve cuántas se ocultaron. La llama toda operación que hace que una memoria ocupe el sitio de
/// otra, dentro de su misma transacción.
///
/// Gana siempre lo privado, aunque la derivada pidiera `team`: compartir por error no se puede
/// deshacer (los demás ya tienen su copia) y volver a compartir es una orden.
///
/// DIFERENCIA DELIBERADA CON NODE: allí la sustituta conservaba su propia visibilidad.
pub(in crate::almacen) fn heredar_privacidad(
    t: &mut Transaccion<'_>,
    origen: IdMemoria,
    derivada: IdMemoria,
) -> Result<u64, ErrorAlmacen> {
    Ok(t.conexion()
        .preparar(HEREDAR)?
        .ejecutar(&[&NumeroJs::from(origen), &NumeroJs::from(derivada)])?)
}

/// Los Sparks compartidos que sustituyen, directamente o por una cadena, a uno privado. Solo los
/// enseña `verificar`: si su dueño los compartió a propósito, ocultarlos sin preguntar sería
/// decidir por él.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn compartidos_que_sustituyen_a_uno_privado(
    l: &Lectura<'_>,
) -> Result<Vec<IdMemoria>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(COMPARTIDOS_SOBRE_PRIVADO)?
        .filas(&[], |f| IdMemoria::leer(f, 0))?)
}

/// ¿Este Spark remoto ya es mío? (`makeAlreadyLocal`, `hive-recall.js`): coincide por
/// `content_hash` con CUALQUIER memoria del corpus (también las supersedidas o de otro tipo, como
/// `findByHash`). Por qué por hash y no por similitud: la identidad de contenido es la fórmula
/// canónica del almacén (`hash_de_contenido`), un solo dueño; así el recall federado y `hive ask`
/// juzgan igual qué es «ya mío» y no vuelven como ajenos los propios Sparks compartidos.
///
/// # Errors
/// [`ErrorAlmacen`] si falla la lectura.
pub fn ya_es_local(l: &Lectura<'_>, trigger: &str, lesson: &str) -> Result<bool, ErrorAlmacen> {
    Ok(por_hash(l, &hash_de_contenido(trigger, lesson))?.is_some())
}
