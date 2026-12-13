//! Fusión de topics (`topics.mergeTopics`, `src/topics.js:290`): reasigna el topic de TODAS las
//! memorias de un topic viejo a uno nuevo. Es metadato puro: no toca vectores, supersedes ni
//! `updated_at` (la fusión es higiene del vocabulario, no un cambio de contenido).
//!
//! Es el único dueño de esta escritura: la consola (`engram almacen topics --fusionar`) y
//! cualquier otro llamador piden la fusión aquí, no repiten el `UPDATE`.
//!
//! Puerta pública: [`fusionar_topics`] y [`ResumenFusion`].

use super::sqlite::Conexion;
use super::transaccion::Transaccion;
use crate::error::ErrorAlmacen;
use crate::vocabulario::normalizar_topic;

/// Reasigna el topic de las memorias de un topic (supersedidas incluidas: son las mismas filas
/// que verá `--incluir-supersedidas`, y dejarlas con el nombre viejo reabriría el cluster).
const REASIGNAR: &str = "UPDATE memories SET topic = ?1 WHERE topic = ?2";

/// Pasa TODAS las memorias del topic `origen` al topic `destino`, tal cual (sin normalizar: lo
/// hace quien llama) y sin tocar `updated_at`. Devuelve las filas movidas.
///
/// Único dueño de esta escritura (auditoría 09/12, M4-15 a): la usan la fusión firmada por el
/// dueño y la canonicalización de formato de los arreglos de datos (`esquema::arreglos`), que
/// antes llevaba su propia copia del mismo `UPDATE`.
///
/// # Errors
/// El de SQLite al ejecutar el `UPDATE`.
pub(crate) fn reasignar_topic(
    c: &Conexion,
    origen: &str,
    destino: &str,
) -> Result<u64, ErrorAlmacen> {
    Ok(c.preparar(REASIGNAR)?.ejecutar(&[&destino, &origen])?)
}

/// Lo que devolvía `mergeTopics`: los dos topics ya normalizados y las filas reasignadas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumenFusion {
    /// Topic de origen, normalizado.
    pub origen: String,
    /// Topic de destino, normalizado.
    pub destino: String,
    /// Memorias reasignadas (0 si no había ninguna con el topic de origen: idempotente).
    pub movidas: u64,
}

/// Fusiona `origen` en `destino`. Ambos se normalizan de FORMATO antes de aplicar (como el alta:
/// «Arquitectura » es «arquitectura»).
///
/// # Errors
/// [`ErrorAlmacen::Regla`] con el mensaje de Node si algún topic queda vacío tras normalizar o si
/// origen y destino coinciden; los fallos de SQLite si falla el `UPDATE`.
pub fn fusionar_topics(
    t: &mut Transaccion<'_>,
    origen: &str,
    destino: &str,
) -> Result<ResumenFusion, ErrorAlmacen> {
    let regla = |m: String| ErrorAlmacen::Regla { mensaje: m };
    let Some(nf) = normalizar_topic(Some(origen)) else {
        return Err(regla(
            "mergeTopics: el topic origen no puede quedar vacío".to_owned(),
        ));
    };
    let Some(nt) = normalizar_topic(Some(destino)) else {
        return Err(regla(
            "mergeTopics: el topic destino no puede quedar vacío".to_owned(),
        ));
    };
    if nf == nt {
        return Err(regla(format!(
            "mergeTopics: origen y destino coinciden («{nt}»)"
        )));
    }
    let movidas = reasignar_topic(t.conexion(), &nf, &nt)?;
    Ok(ResumenFusion {
        origen: nf,
        destino: nt,
        movidas,
    })
}
