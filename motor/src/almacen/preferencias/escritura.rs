//! SQL de las filas de preferencias (`type = 'preference'` de `memories`): alta, cambio en su
//! sitio y, para la puerta antigua `set_preference`, el «crear o tocar» por contenido. Único sitio
//! con ese SQL; el borrado es de [`crate::almacen::memorias::borrar`].
//!
//! Una preferencia nace y vive SIN vector (carril PUSH; fix 4.2.0 de Node: embeberla contaminaba
//! recall, dedup, aristas y colmena sin aportar nada). Su `content_hash` es el canónico
//! ([`hash_de_contenido`]) y es ÚNICO en toda la tabla.
//!
//! [`guardar_preferencia`] (el «crear o tocar» por contenido de `upsertPreference`) YA NO es puerta
//! de ninguna superficie: `set_preference`, el panel y la extensión escriben por un plan, que deja
//! revisión con su origen, y esta función no deja ninguna. Se conserva solo con `cargo test`, como
//! alta rápida de los bancos de pruebas y como la operación que el arnés diferencial reproduce de
//! Node; por eso no existe en el ejecutable.
//!
//! Puerta pública (solo en pruebas): [`guardar_preferencia`].

use super::Entrada;
use crate::almacen::id::IdMemoria;
use crate::almacen::memorias::hash_de_contenido;
#[cfg(test)]
use crate::almacen::memorias::id_por_hash;
use crate::almacen::modelo::tipo_preferencia;
#[cfg(test)]
use crate::almacen::pendientes::ResultadoCreacion;
use crate::almacen::sqlite::NumeroJs;
use crate::almacen::transaccion::Transaccion;
use crate::compat_js::iso_desde_ms;
use crate::error::ErrorAlmacen;

/// SparkStore.upsertPreference (`SparkStore.js:426-436`): tocar la idéntica. Misma sentencia que el
/// toque de una pendiente, pero OTRA regla (subir una preferencia en el orden por tocarla), que
/// muere con la puerta antigua; por eso no se comparte con `pendientes`.
#[cfg(test)]
const TOCAR: &str = "UPDATE memories SET updated_at = ?1 WHERE id = ?2";
/// Alta de una preferencia. `?1` NULL deja que `AUTOINCREMENT` dé el id; con valor, una
/// restauración reinserta la entrada con SU id original. Las fechas van como `Number` de JS (REAL)
/// porque así las ligaba Node y así las comparan las pruebas diferenciales.
const INSERTAR: &str = concat!("INSERT INTO memories (id, trigger, lesson, type, evidence, content_hash, created_at, updated_at, importance, volatility, recall_count, capa, orden) VALUES (?1, ?2, ?3, '", tipo_preferencia!(), "', ?4, ?5, ?6, ?7, 0.7, 0.1, 0, ?8, ?9)");
/// Cambio en su sitio: el id no cambia nunca.
const ACTUALIZAR: &str = concat!("UPDATE memories SET trigger = ?1, lesson = ?2, content_hash = ?3, capa = ?4, orden = ?5, updated_at = ?6 WHERE id = ?7 AND type = '", tipo_preferencia!(), "'");

fn ahora_de(t: &Transaccion<'_>) -> NumeroJs {
    NumeroJs::from(t.lectura().ahora())
}

#[cfg(test)]
/// Crea o toca una PREFERENCIA por `content_hash` (`upsertPreference`), en la capa base y al
/// final. Sin vector.
///
/// El hash es el canónico (`hash_de_contenido`). Antes de 2026-07-02 la preferencia usaba
/// `trigger + lesson` sin separador, y una preferencia editada in situ (que reescribe el hash
/// canónico) dejaba de casar: un `set` idéntico INSERTABA un duplicado. Un solo esquema de
/// identidad evita esa doble vida.
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si el trigger o la lección no son válidos; también si falla la
/// escritura en SQLite.
#[cfg(test)]
pub fn guardar_preferencia(
    t: &mut Transaccion<'_>,
    trigger: &str,
    lesson: &str,
) -> Result<ResultadoCreacion, ErrorAlmacen> {
    if trigger.is_empty() || lesson.is_empty() {
        return Err(ErrorAlmacen::regla(
            "upsertPreference: trigger y lesson son obligatorios",
        ));
    }
    let hash = hash_de_contenido(trigger, lesson);
    let c = t.conexion();
    if let Some(id) = id_por_hash(c, &hash)? {
        c.preparar(TOCAR)?
            .ejecutar(&[&ahora_de(t), &NumeroJs::from(id)])?;
        return Ok(ResultadoCreacion { id, creada: false });
    }
    let id = insertar_fila(t, None, None, None, trigger, lesson, &hash)?;
    Ok(ResultadoCreacion { id, creada: true })
}

/// La sentencia de alta, común a la puerta antigua y al plan.
fn insertar_fila(
    t: &Transaccion<'_>,
    id: Option<IdMemoria>,
    capa: Option<&str>,
    orden: Option<i64>,
    trigger: &str,
    lesson: &str,
    hash: &str,
) -> Result<IdMemoria, ErrorAlmacen> {
    let ahora = t.lectura().ahora();
    let evidencia = format!("Preferencia guardada {}", iso_desde_ms(ahora));
    let c = t.conexion();
    c.preparar(INSERTAR)?.ejecutar(&[
        &id,
        &trigger,
        &lesson,
        &evidencia,
        &hash,
        &NumeroJs::from(ahora),
        &NumeroJs::from(ahora),
        &capa,
        &orden,
    ])?;
    IdMemoria::ultimo_insertado(c)
}

/// Inserta la entrada `e` (capa, orden y textos); con `id`, con ese id exacto (restauración).
/// Devuelve el id de la fila.
pub(super) fn insertar<I>(
    t: &Transaccion<'_>,
    id: Option<IdMemoria>,
    e: &Entrada<I>,
) -> Result<IdMemoria, ErrorAlmacen> {
    insertar_fila(
        t,
        id,
        e.capa.as_ref().map(|c| c.como_texto()),
        e.orden,
        &e.trigger,
        &e.lesson,
        &hash_de_contenido(&e.trigger, &e.lesson),
    )
}

/// `content_hash` de paso para una fila cuyo texto cambia: dos filas pueden intercambiarse el
/// texto dentro de un mismo plan, y escribir el hash definitivo de una mientras la otra aún tiene
/// el suyo violaría la unicidad a medio camino. Nunca casa con un hash real (que es hexadecimal) y
/// es distinto por fila; la aplicación lo sustituye antes de terminar.
pub(super) fn hash_de_paso(id: IdMemoria) -> String {
    format!("preferencia en curso #{id}")
}

/// Cambia en su sitio la fila `id` al estado de `e` con el `content_hash` dado (el canónico o el
/// de paso).
pub(super) fn actualizar<I>(
    t: &Transaccion<'_>,
    id: IdMemoria,
    e: &Entrada<I>,
    hash: &str,
) -> Result<(), ErrorAlmacen> {
    let tocadas = t.conexion().preparar(ACTUALIZAR)?.ejecutar(&[
        &e.trigger,
        &e.lesson,
        &hash,
        &e.capa.as_ref().map(|c| c.como_texto()),
        &e.orden,
        &ahora_de(t),
        &id,
    ])?;
    if tocadas != 1 {
        return Err(super::incoherencia(format!(
            "la preferencia #{id} no estaba al ir a cambiarla"
        )));
    }
    Ok(())
}
