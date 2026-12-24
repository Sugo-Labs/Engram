//! Cerrar y reabrir pendientes, y el histórico de los cerrados (tabla `pendientes_cerradas`, de la
//! que es dueño único).
//!
//! Un pendiente cerrado sale de `memories`: es lo que garantiza que no reaparezca en el recall, las
//! estadísticas, el mapa ni los listados sin que esas consultas sepan nada de cerrados. Cerrar y
//! reabrir son un solo punto de guardado cada uno: el pendiente está vivo o cerrado, nunca en los
//! dos sitios ni en ninguno.
//!
//! La señal de límite de uso (`wake_origin = 'limite'`) no es un encargo: se borra sin histórico.
//!
//! Puerta pública: [`PendienteCerrada`], [`Cierre`], [`listar_cerradas`], [`leer_cerrada`] y, dentro del crate,
//! `cerrar`, `reabrir` y sus tipos de resultado.

use super::estado::{restaurar, DatosDeEstado, Espera};
use super::hash_de_pendiente;
use crate::almacen::esquema::tiene_vida_de_pendientes;
use crate::almacen::id::IdMemoria;
use crate::almacen::memorias::{borrar, id_por_hash};
use crate::almacen::modelo::{definir_fila, tipo_pendiente, CampoFila};
use crate::almacen::nombres_proyecto::poner_nombre_vigente;
use crate::almacen::poda::corte_de_poda;
use crate::almacen::sqlite::{Fila, NumeroJs};
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::almacen::Espacio;
use crate::compat_js::iso_desde_ms;
use crate::error::{ErrorAlmacen, ErrorSqlite};
use crate::json::Valor as Json;

/// Cuánto se guarda un cerrado: el histórico está para deshacer un cierre equivocado y ver con qué
/// prueba se cerró, no para crecer sin fin.
const VIGENCIA_MS: f64 = 180.0 * 24.0 * 60.0 * 60.0 * 1000.0;

/// Columnas que tienen igual la fila viva y la cerrada.
macro_rules! columnas_comunes {
    () => {
        "trigger, lesson, cue_kind, due_at, project_scope, sector, topic, created_at, updated_at, generated_by_model, generated_by_client, generated_by_version, generated_by_provider"
    };
}

const DESPERTAR_DE: &str = concat!(
    "SELECT wake_origin FROM memories WHERE id = ?1 AND type = '",
    tipo_pendiente!(),
    "'"
);
const ARCHIVAR: &str = concat!(
    "INSERT INTO pendientes_cerradas (id, wake_origin, wake_session, ",
    columnas_comunes!(),
    ", carpeta_origen, espera, condicion, despues_de, cierre, prueba, cerrada_por, cerrada_en) SELECT id, wake_origin, wake_session, ",
    columnas_comunes!(),
    ", carpeta_origen, COALESCE(espera, 'asistente'), condicion, despues_de, ?2, ?3, ?4, ?5 FROM memories LEFT JOIN pendientes_estado ON memory_id = id WHERE id = ?1"
);
/// Un cerrado al que se llega por «después de» desde uno vivo se queda: es lo que dice si el vivo sigue
/// esperando a otro o ya le toca ([`super::cadena`]). `UNION` sin repetidos: un círculo también acaba.
const PODAR: &str = "DELETE FROM pendientes_cerradas WHERE cerrada_en < ?1 AND id NOT IN (WITH RECURSIVE cadena(id) AS (SELECT despues_de FROM pendientes_estado WHERE despues_de IS NOT NULL UNION SELECT k.despues_de FROM cadena JOIN pendientes_cerradas k ON k.id = cadena.id WHERE k.despues_de IS NOT NULL) SELECT id FROM cadena)";
const DEVOLVER: &str = concat!(
    "INSERT INTO memories (id, type, evidence, content_hash, wake_origin, wake_session, ",
    columnas_comunes!(),
    ") SELECT id, '",
    tipo_pendiente!(),
    "', ?2, ?3, CASE WHEN ?4 THEN wake_origin END, CASE WHEN ?4 THEN wake_session END, ",
    columnas_comunes!(),
    " FROM pendientes_cerradas WHERE id = ?1"
);
const QUITAR: &str = "DELETE FROM pendientes_cerradas WHERE id = ?1";
macro_rules! leer_cerradas {
    ($resto:literal) => {
        concat!("SELECT id, trigger, lesson, due_at, project_scope, wake_origin, wake_session, created_at, updated_at, carpeta_origen, espera, condicion, despues_de, cierre, prueba, cerrada_por, cerrada_en FROM pendientes_cerradas ", $resto)
    };
}
const ULTIMAS: &str = leer_cerradas!("ORDER BY cerrada_en DESC, id DESC LIMIT ?1");
const UNA: &str = leer_cerradas!("WHERE id = ?1");

definir_fila! {
    /// Un pendiente del histórico, con cómo y con qué prueba se cerró.
    PendienteCerrada {
        id: IdMemoria = "id",
        trigger: String = "trigger",
        lesson: String = "lesson",
        due_at: Option<i64> = "due_at",
        project_scope: Option<String> = "project_scope",
        wake_origin: Option<String> = "wake_origin",
        wake_session: Option<String> = "wake_session",
        created_at: i64 = "created_at",
        updated_at: i64 = "updated_at",
        carpeta_origen: Option<String> = "carpeta_origen",
        espera: Espera = "espera",
        condicion: Option<String> = "condicion",
        despues_de: Option<IdMemoria> = "despues_de",
        cierre: Cierre = "cierre",
        prueba: Option<String> = "prueba",
        cerrada_por: Option<String> = "cerrada_por",
        cerrada_en: i64 = "cerrada_en",
    }
}

/// Por qué se cierra un pendiente.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cierre {
    /// Se ha cumplido.
    Hecho,
    /// Ya no procede.
    Descartado,
}

impl Cierre {
    /// Valor de la columna `cierre`.
    pub fn como_texto(self) -> &'static str {
        match self {
            Cierre::Hecho => "hecho",
            Cierre::Descartado => "descartado",
        }
    }
}

impl CampoFila for Cierre {
    /// El esquema solo admite los dos valores (`CHECK`).
    fn leer(f: &Fila<'_>, i: usize) -> Result<Self, ErrorSqlite> {
        Ok(match f.texto(i)? {
            "descartado" => Cierre::Descartado,
            _ => Cierre::Hecho,
        })
    }
    fn a_json(&self) -> Json {
        Json::Texto(self.como_texto().to_owned())
    }
}

/// Qué pasó al cerrar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResultadoCierre {
    /// Está en el histórico y se puede reabrir.
    Archivado,
    /// Era una señal de límite: borrada sin histórico.
    Borrado,
    /// No hay ningún pendiente vivo con ese id.
    NoExiste,
}

/// Qué pasó al reabrir.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResultadoReapertura {
    /// Vuelve a estar vivo con su id de siempre.
    Reabierto,
    /// No está entre los cerrados, o cambió mientras se calculaba su vector.
    NoExiste,
    /// Hay otra memoria viva con el mismo título y detalle.
    YaHay(IdMemoria),
}

/// `quien` cierra un pendiente: copia al histórico y borra la fila viva en un solo acto. De paso, poda los
/// cerrados hace más de 180 días de los que ya no depende ninguno vivo.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite; el pendiente sigue vivo.
pub(crate) fn cerrar(
    t: &mut Transaccion<'_>,
    id: IdMemoria,
    cierre: Cierre,
    prueba: Option<&str>,
    quien: Option<&str>,
) -> Result<ResultadoCierre, ErrorAlmacen> {
    let Some(despertar) = t.conexion().preparar(DESPERTAR_DE)?.una(&[&id], |f| {
        f.opcional(0, |f, i| f.texto(i).map(str::to_owned))
    })?
    else {
        return Ok(ResultadoCierre::NoExiste);
    };
    if despertar.as_deref() == Some("limite") {
        borrar(t, id)?;
        return Ok(ResultadoCierre::Borrado);
    }
    let ahora = t.lectura().ahora();
    t.anidada(|t| {
        t.conexion().preparar(ARCHIVAR)?.ejecutar(&[
            &id,
            &cierre.como_texto(),
            &prueba,
            &quien,
            &NumeroJs::from(ahora),
        ])?;
        borrar(t, id)?;
        t.conexion()
            .preparar(PODAR)?
            .ejecutar(&[&NumeroJs(corte_de_poda(ahora, VIGENCIA_MS)?)])?;
        Ok(ResultadoCierre::Archivado)
    })
}

/// Devuelve a la vida un cerrado, con su id, sus fechas, su plazo y su estado. `cerrada` es lo que
/// leyó [`leer_cerrada`] y `vector` el de su [`super::estado::texto_a_embeber`], calculado fuera del cerrojo: si el
/// título guardado ya no es ese, no se reabre con un vector ajeno.
///
/// Con el plazo ya vencido vuelve sin despertar: rearmarlo dispararía en el acto un aviso que ya
/// sonó o que nadie espera. Su «después de» vuelve tal cual: no puede cerrar un círculo, porque al
/// buscarlo se cuentan también los cerrados (ver [`super::cadena`]).
///
/// # Errors
///
/// [`ErrorAlmacen`] si el vector no es válido o falla SQLite; el pendiente sigue cerrado.
pub(crate) fn reabrir(
    t: &mut Transaccion<'_>,
    cerrada: &PendienteCerrada,
    vector: &[f32],
    quien: Option<&str>,
) -> Result<ResultadoReapertura, ErrorAlmacen> {
    let id = cerrada.id;
    let Some(c) = leer_cerrada(&t.lectura(), id)?
        .filter(|c| c.trigger == cerrada.trigger && c.condicion == cerrada.condicion)
    else {
        return Ok(ResultadoReapertura::NoExiste);
    };
    let despierta = c.due_at.is_some_and(|d| d > t.lectura().ahora());
    let (origen, sesion) = if despierta {
        (c.wake_origin.as_deref(), c.wake_session.as_deref())
    } else {
        (None, None)
    };
    let hash = hash_de_pendiente(&c.trigger, &c.lesson, origen, sesion);
    if let Some(otra) = id_por_hash(t.conexion(), &hash)? {
        return Ok(ResultadoReapertura::YaHay(otra));
    }
    let estado = DatosDeEstado {
        carpeta_origen: c.carpeta_origen,
        espera: c.espera,
        condicion: c.condicion,
        despues_de: c.despues_de,
    };
    let evidencia = super::evidencia_de_alta(&iso_desde_ms(c.created_at));
    t.anidada(|t| {
        t.conexion().preparar(DEVOLVER)?.ejecutar(&[
            &id,
            &evidencia,
            &hash,
            &NumeroJs(f64::from(u8::from(despierta))),
        ])?;
        t.poner_vector(Espacio::Trigger, id, vector)?;
        // Pudo cerrarse con un nombre que se unió después.
        poner_nombre_vigente(t, id, c.project_scope.as_deref())?;
        restaurar(t, id, &estado, quien)?;
        t.conexion().preparar(QUITAR)?.ejecutar(&[&id])?;
        Ok(ResultadoReapertura::Reabierto)
    })
}

/// Los `limite` últimos cerrados, el más reciente primero. Vacía en una base sin migrar.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn listar_cerradas(
    l: &Lectura<'_>,
    limite: u32,
) -> Result<Vec<PendienteCerrada>, ErrorAlmacen> {
    if !tiene_vida_de_pendientes(l.conexion())? {
        return Ok(Vec::new());
    }
    Ok(l.conexion()
        .preparar(ULTIMAS)?
        .filas(&[&NumeroJs(f64::from(limite))], PendienteCerrada::de_fila)?)
}

/// El cerrado `id`, si está en el histórico.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn leer_cerrada(
    l: &Lectura<'_>,
    id: IdMemoria,
) -> Result<Option<PendienteCerrada>, ErrorAlmacen> {
    if !tiene_vida_de_pendientes(l.conexion())? {
        return Ok(None);
    }
    Ok(l.conexion()
        .preparar(UNA)?
        .una(&[&id], PendienteCerrada::de_fila)?)
}
