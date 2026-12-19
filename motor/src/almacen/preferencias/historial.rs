//! Historial del conjunto: la tabla `preferencias_revisiones`. Una fila por revisión aplicada, con
//! su instantánea COMPLETA (no un diff): deshacer un cambio que tocó varias reglas es restaurar una
//! revisión, y los ids de las preferencias no cambian al retocarlas (spec §2).
//!
//! La revisión vigente es `MAX(revision)` (0 con la tabla vacía) y no se guarda en ningún otro
//! sitio. Solo este módulo escribe la tabla, y solo lo pide [`super::aplicacion`].
//!
//! Lo leído es entrada no fiable: un origen desconocido, una instantánea o unas cuentas ilegibles
//! dan [`MotivoPreferencias::RevisionCorrupta`], nunca un pánico.
//!
//! Puerta pública: [`revision_vigente`], [`listar_revisiones`], [`leer_revision`],
//! [`ResumenDeRevision`] y [`RevisionGuardada`].

use super::cuentas::Cuenta;
use super::instantanea::Instantanea;
use super::textos::Resumen;
use super::{error, Origen, Revision};
use crate::almacen::esquema::tiene_esquema_de_capas;
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::error::{ErrorAlmacen, MotivoPreferencias};
use crate::json::{self, Valor};

const VIGENTE: &str = "SELECT MAX(revision) FROM preferencias_revisiones";
const HAY_REVISIONES: &str = "SELECT 1 FROM preferencias_revisiones LIMIT 1";
const INSERTAR: &str = "INSERT INTO preferencias_revisiones (revision, creada_en, origen, resumen, cuentas, instantanea) VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
const LISTAR: &str = "SELECT revision, creada_en, origen, resumen FROM preferencias_revisiones ORDER BY revision DESC LIMIT ?1";
const LEER: &str = "SELECT revision, creada_en, origen, resumen, cuentas, instantanea FROM preferencias_revisiones WHERE revision = ?1";
const LEER_INSTANTANEA: &str =
    "SELECT instantanea FROM preferencias_revisiones WHERE revision = ?1";

/// Lo que se lista de una revisión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumenDeRevision {
    /// Número.
    pub revision: Revision,
    /// Instante de creación, ms desde la época.
    pub creada_en: i64,
    /// Quién la aplicó.
    pub origen: Origen,
    /// Resumen del cambio.
    pub resumen: String,
}

/// Una revisión entera, ya interpretada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RevisionGuardada {
    /// Número, fecha, origen y resumen.
    pub resumen: ResumenDeRevision,
    /// Cuentas de las entradas que desaparecieron en ella.
    pub cuentas: Vec<Cuenta>,
    /// El conjunto tal como quedó.
    pub instantanea: Instantanea,
}

fn corrupta(revision: i64, detalle: impl Into<String>) -> ErrorAlmacen {
    error(MotivoPreferencias::RevisionCorrupta {
        revision,
        detalle: detalle.into(),
    })
}

/// Revisión de una celda leída de la base.
fn revision_de_celda(valor: i64) -> Result<Revision, ErrorAlmacen> {
    Revision::nueva(valor).map_err(|_| corrupta(valor, "número de revisión negativo"))
}

/// La revisión vigente: la mayor del historial, o 0 si está vacío.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite; [`MotivoPreferencias::RevisionCorrupta`] si la mayor es
/// negativa.
pub fn revision_vigente(l: &Lectura<'_>) -> Result<Revision, ErrorAlmacen> {
    // Base sin migrar: aún no existe el historial, así que no hay ningún cambio aplicado.
    if !tiene_esquema_de_capas(l.conexion())? {
        return Ok(Revision::CERO);
    }
    let maxima = l
        .conexion()
        .preparar(VIGENTE)?
        .una(&[], |f| f.opcional(0, |f, i| f.entero(i)))?
        .flatten();
    maxima.map_or(Ok(Revision::CERO), revision_de_celda)
}

/// Si el historial tiene alguna revisión (la 0 incluida).
pub(super) fn hay_revisiones(l: &Lectura<'_>) -> Result<bool, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(HAY_REVISIONES)?
        .una(&[], |_| Ok(()))?
        .is_some())
}

/// Escribe una revisión. Solo la llama la aplicación, dentro de su punto de guardado.
pub(super) fn insertar(
    t: &Transaccion<'_>,
    revision: Revision,
    origen: Origen,
    resumen: &Resumen,
    cuentas: &[Cuenta],
    instantanea: &Instantanea,
) -> Result<(), ErrorAlmacen> {
    let escribir = |v: &Valor| {
        json::escribir(v)
            .map_err(|e| super::incoherencia(format!("no se pudo serializar la revisión: {e}")))
    };
    let cuentas = escribir(&Valor::Lista(cuentas.iter().map(Cuenta::a_json).collect()))?;
    let instantanea = escribir(&instantanea.a_json())?;
    t.conexion().preparar(INSERTAR)?.ejecutar(&[
        &revision.valor(),
        &t.lectura().ahora(),
        &origen.como_texto(),
        &resumen.como_texto(),
        &cuentas,
        &instantanea,
    ])?;
    Ok(())
}

/// Las últimas `limite` revisiones, la más reciente primero.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite; [`MotivoPreferencias::RevisionCorrupta`] si una fila trae un
/// número negativo o un origen desconocido.
pub fn listar_revisiones(
    l: &Lectura<'_>,
    limite: usize,
) -> Result<Vec<ResumenDeRevision>, ErrorAlmacen> {
    // Base sin migrar: no hay historial que listar.
    if !tiene_esquema_de_capas(l.conexion())? {
        return Ok(Vec::new());
    }
    let limite = i64::try_from(limite).unwrap_or(i64::MAX);
    l.conexion()
        .preparar(LISTAR)?
        .filas(&[&limite], |f| {
            Ok((
                f.entero(0)?,
                f.entero(1)?,
                f.texto(2)?.to_owned(),
                f.texto(3)?.to_owned(),
            ))
        })?
        .into_iter()
        .map(|(r, creada_en, origen, resumen)| resumen_de(r, creada_en, &origen, resumen))
        .collect()
}

fn resumen_de(
    revision: i64,
    creada_en: i64,
    origen: &str,
    resumen: String,
) -> Result<ResumenDeRevision, ErrorAlmacen> {
    Ok(ResumenDeRevision {
        revision: revision_de_celda(revision)?,
        creada_en,
        origen: Origen::desde_texto(origen)
            .ok_or_else(|| corrupta(revision, "origen desconocido"))?,
        resumen,
    })
}

/// La revisión `revision` entera (cuentas e instantánea interpretadas), si existe.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite; [`MotivoPreferencias::RevisionCorrupta`] si algo de la fila no
/// se puede interpretar.
pub fn leer_revision(
    l: &Lectura<'_>,
    revision: Revision,
) -> Result<Option<RevisionGuardada>, ErrorAlmacen> {
    // Base sin migrar: ninguna revisión existe.
    if !tiene_esquema_de_capas(l.conexion())? {
        return Ok(None);
    }
    let fila = l
        .conexion()
        .preparar(LEER)?
        .una(&[&revision.valor()], |f| {
            Ok((
                f.entero(0)?,
                f.entero(1)?,
                f.texto(2)?.to_owned(),
                f.texto(3)?.to_owned(),
                f.texto(4)?.to_owned(),
                f.texto(5)?.to_owned(),
            ))
        })?;
    let Some((r, creada_en, origen, resumen, cuentas, instantanea)) = fila else {
        return Ok(None);
    };
    Ok(Some(RevisionGuardada {
        resumen: resumen_de(r, creada_en, &origen, resumen)?,
        cuentas: Cuenta::lista_desde_texto(&cuentas).map_err(|d| corrupta(r, d))?,
        instantanea: Instantanea::desde_texto(&instantanea).map_err(|d| corrupta(r, d))?,
    }))
}

/// Solo la instantánea de `revision` (lo que necesita restaurar), si existe.
pub(super) fn leer_instantanea(
    l: &Lectura<'_>,
    revision: Revision,
) -> Result<Option<Instantanea>, ErrorAlmacen> {
    l.conexion()
        .preparar(LEER_INSTANTANEA)?
        .una(&[&revision.valor()], |f| f.texto(0).map(str::to_owned))?
        .map(|texto| Instantanea::desde_texto(&texto).map_err(|d| corrupta(revision.valor(), d)))
        .transpose()
}
