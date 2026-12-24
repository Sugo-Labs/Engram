//! Memoria prospectiva y despertares (`SparkStore.js:396-825`); el handoff vive en el submódulo
//! [`handoff`], con el mismo reparto que tiene en Node (capa efímera aparte). Las preferencias se
//! mudaron en 5.1.0 a su dueño, [`super::preferencias`] (único que las escribe).
//!
//! - Pendiente (`type = 'prospective'`): intención diferida; SÍ lleva el vector del trigger, que
//!   es su cue por similitud; NO lleva el de la lesson (`modelo::lleva_vector`, su único dueño). Muere por `done`/`cancel`, nunca por tiempo.
//! - Despertar: pendiente con hora y `wake_origin` no nulo; el reloj del demonio se arma contra la
//!   menor `due_at`.
//!
//! Divergencias frente a Node (§9.2): DA-5 (el vector del trigger se valida al escribir) y DA-4
//! en [`actualizar_pendiente`] (F-4: Node escribía la fila, esperaba al embebedor y recién luego
//! cambiaba el vector, dejando fila nueva con vector viejo si el embebido fallaba; aquí el vector
//! llega ya calculado y fila y vector van en un solo punto de guardado). Los mensajes de error y
//! el orden de las comprobaciones son los de Node.
//!
//! Un pendiente cerrado no se queda aquí: pasa al histórico de [`cierre`]. Lo que se sabe de uno vivo
//! además de su fila (origen, a quién espera, revisión) es de [`estado`]; cuál va después de cuál, de [`cadena`].
//!
//! Puerta pública: [`insertar_pendiente`], [`insertar_si_no_hay_parecida`], [`actualizar_pendiente`],
//! [`listar_pendientes`], [`pendientes_vencidas`], [`proximo_despertar`], [`despertares_vencidos`],
//! [`limite_de_sesion`], [`fijar_limite`], [`limpiar_despertar`], [`ResultadoCreacion`] y los
//! tipos de entrada.

pub mod cadena;
pub mod cierre;
pub mod estado;
pub mod handoff;

use self::cadena::{espera_de, exigir_anterior};
use self::estado::{anotar_alta, DatosDeEstado, Espera};
use super::esquema::tiene_vida_de_pendientes;
use super::id::IdMemoria;
use super::memorias::{hash_de_contenido, id_por_hash, PONER_HASH};
use super::modelo::{tipo_pendiente, Despertar, LimiteDespertar, Pendiente, PendienteVencida};
use super::nombres_proyecto::{leer_nombres, nombre_vigente};
use super::recuperacion::{candidatos_similares_entre, CandidatoSimilar};
use super::sqlite::NumeroJs;
use super::transaccion::{Lectura, Transaccion};
use super::Espacio;
use crate::compat_js::{instante_js_valido, iso_desde_ms, longitud_utf16, recortar_js};
use crate::error::ErrorAlmacen;
use crate::vocabulario::{clave_de_ambito, clave_de_casado};
use std::collections::HashSet;

/// Tope del trigger de una pendiente (`SparkStore.js:509`), en unidades UTF-16 como `.length`.
pub(crate) const TRIGGER_MAX: usize = 150;
/// Tope del detalle de una pendiente (`SparkStore.js:516`).
pub(crate) const LESSON_MAX: usize = 500;

/// Tocar una pendiente idéntica en vez de duplicarla (criterio de `insertMemory`).
const TOCAR: &str = "UPDATE memories SET updated_at = ?1 WHERE id = ?2";
/// SparkStore.insertPendingSync (`SparkStore.js:543-548`).
const INSERTAR_PENDIENTE: &str = concat!("INSERT INTO memories (trigger, lesson, type, evidence, content_hash, created_at, updated_at, cue_kind, due_at, project_scope, sector, topic, wake_origin, wake_session, generated_by_model, generated_by_client, generated_by_version, generated_by_provider) VALUES (?1, ?2, '", tipo_pendiente!(), "', ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)");
/// Desempates por `id` (ver `memorias.rs`): el orden en empate de fecha no lo fija ningún motor.
/// SparkStore.listPending (`SparkStore.js:579`): tres tramos (vencida, con plazo, por evento).
/// El estado va aparte para poder leer también una base sin migrar, que no tiene su tabla.
macro_rules! listar_pendientes_sql {
    ($estado:expr, $union:literal) => {
        concat!("SELECT id, trigger, lesson, cue_kind, due_at, project_scope, created_at, updated_at, wake_origin, wake_session, generated_by_client, generated_by_model, ", $estado, " FROM memories", $union, " WHERE type = '", tipo_pendiente!(), "' AND superseded_by IS NULL ORDER BY CASE WHEN due_at IS NOT NULL AND due_at <= ?1 THEN 0 WHEN due_at IS NOT NULL THEN 1 ELSE 2 END ASC, due_at ASC, updated_at DESC, id ASC")
    };
}
const LISTAR_PENDIENTES: &str = listar_pendientes_sql!(concat!("carpeta_origen, COALESCE(espera, 'asistente'), revisada_en, revisada_por, COALESCE(veces_dicha, 0), dicha_en, pospuesta_hasta, condicion, despues_de, ", espera_de!()), " LEFT JOIN pendientes_estado ON memory_id = id");
const LISTAR_PENDIENTES_SIN_ESTADO: &str = listar_pendientes_sql!(
    "NULL, 'asistente', NULL, NULL, 0, NULL, NULL, NULL, NULL, NULL",
    ""
);
/// SparkStore.duePending (`SparkStore.js:611`).
const VENCIDAS: &str = concat!("SELECT id, trigger, lesson, due_at, project_scope, wake_origin, wake_session FROM memories WHERE type = '", tipo_pendiente!(), "' AND superseded_by IS NULL AND due_at IS NOT NULL AND due_at <= ?1 ORDER BY due_at ASC, id ASC");
/// SparkStore.updatePending, lectura previa (`SparkStore.js:633`).
const PENDIENTE_ACTUAL: &str = concat!("SELECT trigger, lesson, cue_kind, due_at, wake_origin, wake_session FROM memories WHERE id = ?1 AND type = '", tipo_pendiente!(), "'");
/// SparkStore.updatePending, el UPDATE (`SparkStore.js:682`).
const ACTUALIZAR_PENDIENTE: &str = "UPDATE memories SET trigger = ?1, lesson = ?2, cue_kind = ?3, due_at = ?4, wake_origin = ?5, content_hash = ?6, updated_at = ?7 WHERE id = ?8";
/// SparkStore.nextWake (`SparkStore.js:747`). Node liga el mismo valor dos veces; `?1` lo reutiliza.
const PROXIMO_DESPERTAR: &str = concat!("SELECT id, due_at FROM memories WHERE type = '", tipo_pendiente!(), "' AND superseded_by IS NULL AND wake_origin IS NOT NULL AND due_at IS NOT NULL AND (?1 IS NULL OR due_at > ?1) ORDER BY due_at ASC, id ASC LIMIT 1");
/// SparkStore.dueWakes (`SparkStore.js:762`).
const DESPERTARES_VENCIDOS: &str = concat!("SELECT id, trigger, lesson, due_at, project_scope, wake_origin, wake_session FROM memories WHERE type = '", tipo_pendiente!(), "' AND superseded_by IS NULL AND wake_origin IS NOT NULL AND due_at IS NOT NULL AND due_at <= ?1 ORDER BY due_at ASC, id ASC");
/// SparkStore.wakeLimiteDe (`SparkStore.js:779`).
const LIMITE_DE_SESION: &str = concat!(
    "SELECT id, trigger FROM memories WHERE type = '",
    tipo_pendiente!(),
    "' AND superseded_by IS NULL AND wake_origin = 'limite' AND wake_session = ?1"
);
/// SparkStore.upsertWakeLimite, fila ya viva (`SparkStore.js:805`).
const MOVER_LIMITE: &str =
    "UPDATE memories SET due_at = ?1, lesson = ?2, content_hash = ?3, updated_at = ?4 WHERE id = ?5";
/// SparkStore.clearWake (`SparkStore.js:824`).
const LIMPIAR_DESPERTAR: &str =
    "UPDATE memories SET wake_origin = NULL, wake_session = NULL WHERE id = ?1";

/// Lo que devuelven `upsertPreference` (ahora en `preferencias::guardar_preferencia`, solo con `cargo test`),
/// `insertPendingSync` y `upsertHandoff`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResultadoCreacion {
    /// Identificador de la fila.
    pub id: IdMemoria,
    /// `false` si ya existía y solo se tocó o se pisó.
    pub creada: bool,
}

/// Datos de una pendiente nueva (`insertPendingSync`). Todos los textos son opcionales salvo
/// `trigger` y `cue_kind`; `vector` es el del trigger, ya embebido.
#[derive(Debug, Clone, Default)]
pub struct NuevaPendiente<'a> {
    /// Texto corto que identifica la acción.
    pub trigger: &'a str,
    /// Detalle; sin él (o en blanco) se reutiliza el trigger.
    pub lesson: Option<&'a str>,
    /// `event` o `time`.
    pub cue_kind: &'a str,
    /// Instante de vencimiento (ms epoch); solo con cue `time`.
    pub due_at: Option<i64>,
    /// Ámbito de proyecto.
    pub project_scope: Option<&'a str>,
    /// Sector.
    pub sector: Option<&'a str>,
    /// Topic.
    pub topic: Option<&'a str>,
    /// `usuario` o `limite`; solo con cue `time`.
    pub wake_origin: Option<&'a str>,
    /// Sesión de cliente a despertar al vencer.
    pub wake_session: Option<&'a str>,
    /// Modelo que la propuso.
    pub generated_by_model: Option<&'a str>,
    /// Cliente MCP de origen.
    pub generated_by_client: Option<&'a str>,
    /// Versión del cliente de origen.
    pub generated_by_version: Option<&'a str>,
    /// Proveedor del modelo.
    pub generated_by_provider: Option<&'a str>,
    /// Carpeta de la sesión que lo crea (ruta absoluta), si se sabe.
    pub carpeta_origen: Option<&'a str>,
    /// De quién depende el siguiente paso.
    pub espera: Espera,
    /// Condición en lenguaje natural con la que toca hacerlo.
    pub condicion: Option<&'a str>,
    /// Pendiente vivo al que va detrás.
    pub despues_de: Option<IdMemoria>,
    /// Vector de su [`estado::texto_a_embeber`], ya embebido.
    pub vector: &'a [f32],
}

/// Lo que devuelve [`insertar_si_no_hay_parecida`].
#[derive(Debug, Clone, PartialEq)]
pub enum ResultadoAlta {
    /// Alta hecha, o ya existía una idéntica.
    Hecha(ResultadoCreacion),
    /// No se insertó nada: ya hay una viva parecida en el mismo proyecto.
    Parecida(CandidatoSimilar),
    /// No se insertó nada: ya hay una con el mismo título y detalle, pero con otra condición u otro
    /// «después de». Tocarla sin más perdería lo que pide esta.
    IgualConOtraCondicion(IdMemoria),
}

/// Un alta ya validada: lo que se calcula de la entrada antes de escribir.
struct AltaValidada<'a> {
    leccion: &'a str,
    hash: String,
    /// El proyecto con su nombre vigente: con él se busca la repetida y se guarda.
    ambito: Option<String>,
}

fn ahora_de(t: &Transaccion<'_>) -> NumeroJs {
    NumeroJs::from(t.lectura().ahora())
}

/// Invariante del despertar: solo una pendiente con hora (cue `time`) puede despertar, porque el
/// reloj del demonio se arma contra `due_at`; sobre una `event` sería una promesa que nadie puede
/// cumplir (`SparkStore.#validarWake`).
fn validar_despertar(
    quien: &str,
    wake_origin: Option<&str>,
    cue_kind: &str,
) -> Result<(), ErrorAlmacen> {
    let Some(origen) = wake_origin else {
        return Ok(());
    };
    if origen != "usuario" && origen != "limite" {
        return Err(ErrorAlmacen::regla(format!(
            "{quien}: wake_origin debe ser 'usuario' o 'limite'"
        )));
    }
    if cue_kind != "time" {
        return Err(ErrorAlmacen::regla(format!(
            "{quien}: el despertar (wake) exige cue \"time\" con due_at"
        )));
    }
    Ok(())
}

/// `content_hash` de una pendiente. Las de origen `limite` incorporan su sesión: dos sesiones
/// cortadas por el mismo límite generan EXACTAMENTE el mismo texto y, como el hash es UNIQUE y la
/// clave del dedup, las fundiría en una fila (la segunda sesión no despertaría nunca). Con la
/// sesión dentro cada una tiene la suya y el dedup sigue valiendo dentro de la misma sesión.
///
/// Único dueño de la fórmula: la usan el alta, la edición, el movimiento del límite y
/// `migrar_hashes_legacy`; todo sale de columnas guardadas (`trigger`, `lesson`, `wake_origin`,
/// `wake_session`), así que la migración puede reconstruirlo sin reescribirlo en cada `repair`.
pub(crate) fn hash_de_pendiente(
    trigger: &str,
    lesson: &str,
    wake_origin: Option<&str>,
    wake_session: Option<&str>,
) -> String {
    match (wake_origin, wake_session) {
        (Some("limite"), Some(sesion)) if !sesion.is_empty() => {
            hash_de_contenido(trigger, &format!("{lesson}\u{0}{sesion}"))
        }
        _ => hash_de_contenido(trigger, lesson),
    }
}

/// Inserta una acción pendiente con el vector de su trigger (`insertPendingSync`), idempotente por
/// `content_hash`. Invariante de dominio: cue `time` EXIGE `due_at` entero positivo; cue `event`
/// no admite `due_at` (así el barrido temporal nunca ve una pendiente por evento).
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si el cue `time` no trae `due_at` entero positivo, si el cue `event`
/// lo trae, o si el vector no es válido; también si falla la escritura en SQLite.
pub fn insertar_pendiente(
    t: &mut Transaccion<'_>,
    p: &NuevaPendiente<'_>,
) -> Result<ResultadoCreacion, ErrorAlmacen> {
    let alta = validar_alta(t, p)?;
    escribir_alta(t, p, &alta)
}

/// [`insertar_pendiente`] salvo que ya haya otra viva del MISMO proyecto cuyo título se parezca al
/// menos `parecido.umbral` (sin `parecido` no se mira): entonces no inserta y dice cuál. Se mira dentro de la transacción que inserta, así
/// que dos sesiones que apuntan lo mismo a la vez no acaban con dos. Una idéntica sigue el camino de
/// siempre (se toca y no se duplica).
///
/// # Errors
///
/// Los de [`insertar_pendiente`].
pub fn insertar_si_no_hay_parecida(
    t: &mut Transaccion<'_>,
    p: &NuevaPendiente<'_>,
    parecido: Option<Parecido<'_>>,
) -> Result<ResultadoAlta, ErrorAlmacen> {
    let alta = validar_alta(t, p)?;
    let l = t.lectura();
    match (id_por_hash(t.conexion(), &alta.hash)?, parecido) {
        (Some(id), _) => {
            let guardado = estado::leer(&l, id)?;
            let pide = |pedido: bool, igual: bool| pedido && !igual;
            if pide(
                p.condicion.is_some(),
                p.condicion == guardado.condicion.as_deref(),
            ) || pide(p.despues_de.is_some(), p.despues_de == guardado.despues_de)
            {
                return Ok(ResultadoAlta::IgualConOtraCondicion(id));
            }
        }
        (None, Some(parecido)) => {
            if let Some(c) = parecida_viva(&l, p, alta.ambito.as_deref(), parecido)? {
                return Ok(ResultadoAlta::Parecida(c));
            }
        }
        (None, None) => {}
    }
    escribir_alta(t, p, &alta).map(ResultadoAlta::Hecha)
}

/// Con qué se busca una repetida al dar de alta.
#[derive(Debug, Clone, Copy)]
pub struct Parecido<'a> {
    /// Vector del título SOLO, sin la condición: con ella, dos encargos distintos para el mismo
    /// momento («cuando se publique…») se parecerían por lo que comparten y no por lo que piden.
    pub titulo: &'a [f32],
    /// Desde qué parecido se da por repetida.
    pub umbral: f64,
}

/// La pendiente viva del mismo proyecto más parecida a `p`: la que se llama igual o, si no, la de
/// vector más cercano a su título. Las señales de límite no cuentan: su
/// texto es siempre el mismo y no son encargos.
fn parecida_viva(
    l: &Lectura<'_>,
    p: &NuevaPendiente<'_>,
    ambito: Option<&str>,
    parecido: Parecido<'_>,
) -> Result<Option<CandidatoSimilar>, ErrorAlmacen> {
    let clave = clave_de_ambito(ambito);
    let del_proyecto: Vec<Pendiente> = listar_pendientes(l, None, l.ahora())?
        .into_iter()
        .filter(|f| !f.es_senal_de_limite() && clave_de_ambito(f.project_scope.as_deref()) == clave)
        .collect();
    // Una guardada con condición tiene un vector que no es solo el de su título: la que se llama
    // igual se reconoce por el nombre.
    let titulo = clave_de_casado(p.trigger);
    if let Some(f) = del_proyecto
        .iter()
        .find(|f| clave_de_casado(&f.trigger) == titulo)
    {
        return Ok(Some(CandidatoSimilar {
            id: f.id,
            trigger: f.trigger.clone(),
            topic: None,
            created_at: f.created_at,
            similitud: 1.0,
        }));
    }
    let admitidas: HashSet<IdMemoria> = del_proyecto.iter().map(|f| f.id).collect();
    let similares = candidatos_similares_entre(l, parecido.titulo, 1, &admitidas, parecido.umbral)?;
    Ok(similares.into_iter().next())
}

fn validar_alta<'a>(
    t: &Transaccion<'_>,
    p: &NuevaPendiente<'a>,
) -> Result<AltaValidada<'a>, ErrorAlmacen> {
    if recortar_js(p.trigger).is_empty() {
        return Err(ErrorAlmacen::regla(
            "insertPending: trigger es obligatorio (string no vacío)",
        ));
    }
    let largo = longitud_utf16(p.trigger);
    if largo > TRIGGER_MAX {
        return Err(ErrorAlmacen::regla(format!(
            "insertPending: trigger de {largo} chars supera el máximo de {TRIGGER_MAX}"
        )));
    }
    // Sin detalle propio se reutiliza el trigger: `lesson` es NOT NULL y un Spark exige lesson no
    // vacía; el render deduplica la segunda línea cuando coincide con el trigger.
    let leccion = match p.lesson {
        Some(l) if !recortar_js(l).is_empty() => l,
        _ => p.trigger,
    };
    let largo = longitud_utf16(leccion);
    if largo > LESSON_MAX {
        return Err(ErrorAlmacen::regla(format!(
            "insertPending: lesson de {largo} chars supera el máximo de {LESSON_MAX}"
        )));
    }
    if p.cue_kind != "event" && p.cue_kind != "time" {
        return Err(ErrorAlmacen::regla(
            "insertPending: cueKind debe ser 'event' o 'time'",
        ));
    }
    if p.cue_kind == "time" {
        if !p.due_at.is_some_and(|d| d > 0) {
            return Err(ErrorAlmacen::regla(
                "insertPending: cue \"time\" exige due_at (ms epoch entero > 0)",
            ));
        }
        // Causa raíz: un `due_at` entre 8,64e15 y 2^53-1 se guardaba y DESPUÉS la herramienta no
        // podía fechar el aviso («Invalid time value»): el alta quedaba escrita y el cliente veía
        // un error. Se rechaza antes de escribir, con el mismo texto que ya veía el cliente.
        if !p.due_at.is_some_and(instante_js_valido) {
            return Err(ErrorAlmacen::regla("Invalid time value"));
        }
    } else if p.due_at.is_some() {
        return Err(ErrorAlmacen::regla(
            "insertPending: cue \"event\" no admite due_at (lo dispara el contexto, no el reloj)",
        ));
    }
    validar_despertar("insertPending", p.wake_origin, p.cue_kind)?;
    t.validar_vector(Espacio::Trigger, None, p.vector)?;

    if let Some(anterior) = p.despues_de {
        exigir_anterior(&t.lectura(), None, anterior)?;
    }
    let hash = hash_de_pendiente(p.trigger, leccion, p.wake_origin, p.wake_session);
    let ambito = nombre_vigente(&t.lectura(), p.project_scope)?;
    Ok(AltaValidada {
        leccion,
        hash,
        ambito,
    })
}

fn escribir_alta(
    t: &mut Transaccion<'_>,
    p: &NuevaPendiente<'_>,
    AltaValidada {
        leccion,
        hash,
        ambito,
    }: &AltaValidada<'_>,
) -> Result<ResultadoCreacion, ErrorAlmacen> {
    let ahora = t.lectura().ahora();
    t.anidada(|t| {
        let c = t.conexion();
        if let Some(id) = id_por_hash(c, hash)? {
            // Misma acción y detalle ya pendientes: no se duplica (criterio de `insertMemory`).
            c.preparar(TOCAR)?
                .ejecutar(&[&NumeroJs::from(ahora), &NumeroJs::from(id)])?;
            return Ok(ResultadoCreacion { id, creada: false });
        }
        let evidencia = evidencia_de_alta(&iso_desde_ms(ahora));
        let due = (p.cue_kind == "time")
            .then_some(p.due_at)
            .flatten()
            .map(NumeroJs::from);
        c.preparar(INSERTAR_PENDIENTE)?.ejecutar(&[
            &p.trigger,
            leccion,
            &evidencia,
            hash,
            &NumeroJs::from(ahora),
            &NumeroJs::from(ahora),
            &p.cue_kind,
            &due,
            ambito,
            &p.sector,
            &p.topic,
            &p.wake_origin,
            &p.wake_session,
            &p.generated_by_model,
            &p.generated_by_client,
            &p.generated_by_version,
            &p.generated_by_provider,
        ])?;
        let id = IdMemoria::ultimo_insertado(c)?;
        // Se embebe SOLO el trigger (cue event): sin vector no afloraría por similitud. Node pasaba por
        // `insertMissingVector`, que comprobaba antes si había vector; una fila recién insertada no
        // puede tenerlo (los ids AUTOINCREMENT no se reutilizan y la cascada limpia al borrar).
        t.poner_vector(Espacio::Trigger, id, p.vector)?;
        let datos = DatosDeEstado {
            carpeta_origen: p.carpeta_origen.map(str::to_owned),
            espera: p.espera,
            condicion: p.condicion.map(str::to_owned),
            despues_de: p.despues_de,
        };
        anotar_alta(t, id, &datos)?;
        Ok(ResultadoCreacion { id, creada: true })
    })
}

/// `evidence` de una pendiente: cuándo se apuntó. Reabrir una cerrada la rehace con su fecha de alta.
fn evidencia_de_alta(fecha: &str) -> String {
    format!("Acción pendiente registrada {fecha}")
}

/// Cambios pedidos a una pendiente (`updatePending`). `None` = no tocar; en `due_at` y
/// `wake_origin`, `Some(None)` = poner NULL (quitar el plazo o el despertar).
#[derive(Debug, Clone, Default)]
pub struct CambiosPendiente<'a> {
    /// Nuevo trigger.
    pub trigger: Option<&'a str>,
    /// Nueva lesson.
    pub lesson: Option<&'a str>,
    /// Nuevo vencimiento (ms epoch); `Some(None)` lo quita.
    pub due_at: Option<Option<i64>>,
    /// Nuevo tipo de cue: `event` o `time`.
    pub cue_kind: Option<&'a str>,
    /// Nuevo origen del despertar; `Some(None)` lo quita.
    pub wake_origin: Option<Option<&'a str>>,
}

/// Lo que devolvía `updatePending`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultadoActualizacion {
    /// `true` si la pendiente existía y era una acción pendiente.
    pub actualizada: bool,
    /// Se cambió el vector del trigger.
    pub vector_cambiado: bool,
    /// Columnas que cambiaron (`trigger`, `lesson`, `cue_kind`, `due_at`, `wake_origin`).
    pub campos_cambiados: Vec<&'static str>,
}

/// Actualiza una pendiente en su sitio (`updatePending`). Si cambia el trigger exige el vector
/// nuevo en `vector_nuevo` (el llamador lo embebe ANTES y fuera del cerrojo, F-4).
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si la pendiente no existe, los cambios violan el invariante del cue, o
/// cambia el trigger sin `vector_nuevo`; también si falla la escritura en SQLite.
pub fn actualizar_pendiente(
    t: &mut Transaccion<'_>,
    id: IdMemoria,
    cambios: &CambiosPendiente<'_>,
    vector_nuevo: Option<&[f32]>,
) -> Result<ResultadoActualizacion, ErrorAlmacen> {
    type Fila = (
        String,
        String,
        Option<String>,
        Option<i64>,
        Option<String>,
        Option<String>,
    );
    t.anidada(|t| {
        let c = t.conexion();
        let fila: Fila = c
            .preparar(PENDIENTE_ACTUAL)?
            .una(&[&NumeroJs::from(id)], |f| {
                Ok((
                    f.texto(0)?.to_owned(),
                    f.texto(1)?.to_owned(),
                    f.opcional(2, |f, i| f.texto(i).map(str::to_owned))?,
                    f.opcional(3, |f, i| f.entero(i))?,
                    f.opcional(4, |f, i| f.texto(i).map(str::to_owned))?,
                    f.opcional(5, |f, i| f.texto(i).map(str::to_owned))?,
                ))
            })?
            .ok_or_else(|| {
                ErrorAlmacen::regla(format!(
                    "updatePending: id {id} no existe o no es una acción pendiente"
                ))
            })?;
        let (trigger, leccion, cue, due, wake_origen, wake_sesion) = fila;

        let n_trigger = cambios.trigger.unwrap_or(&trigger);
        let n_leccion = cambios.lesson.unwrap_or(&leccion);
        let n_cue = cambios.cue_kind.or(cue.as_deref());
        let mut n_due = cambios.due_at.unwrap_or(due);
        let n_wake = cambios.wake_origin.unwrap_or(wake_origen.as_deref());
        let n_cue = n_cue.unwrap_or("");
        if n_cue != "event" && n_cue != "time" {
            return Err(ErrorAlmacen::regla(
                "updatePending: cueKind debe ser 'event' o 'time'",
            ));
        }
        if n_cue == "time" {
            if !n_due.is_some_and(|d| d > 0) {
                return Err(ErrorAlmacen::regla(
                    "updatePending: cue \"time\" exige due_at (ms epoch entero > 0)",
                ));
            }
            // Mismo dueño y misma causa que en el alta: un `due_at` por encima del rango de `Date`
            // dejaba la fila escrita y `pending list` fallaba después con «Invalid time value».
            if !n_due.is_some_and(instante_js_valido) {
                return Err(ErrorAlmacen::regla("Invalid time value"));
            }
        } else {
            n_due = None; // el cue `event` nunca lleva reloj
        }
        // Se valida con el cue RESULTANTE: pasar una despertadora a `event` sin quitarle el
        // despertar dejaría una fila sin hora que el reloj nunca vería.
        validar_despertar("updatePending", n_wake, n_cue)?;
        let largo = longitud_utf16(n_trigger);
        if !n_trigger.is_empty() && largo > TRIGGER_MAX {
            return Err(ErrorAlmacen::regla(format!(
                "updatePending: trigger de {largo} chars supera el máximo de {TRIGGER_MAX}"
            )));
        }
        let largo = longitud_utf16(n_leccion);
        if !n_leccion.is_empty() && largo > LESSON_MAX {
            return Err(ErrorAlmacen::regla(format!(
                "updatePending: lesson de {largo} chars supera el máximo de {LESSON_MAX}"
            )));
        }

        let trigger_cambia = cambios.trigger.is_some_and(|x| x != trigger);
        let mut cambiados: Vec<&'static str> = Vec::new();
        if n_trigger != trigger {
            cambiados.push("trigger");
        }
        if n_leccion != leccion {
            cambiados.push("lesson");
        }
        if Some(n_cue) != cue.as_deref() {
            cambiados.push("cue_kind");
        }
        if n_due != due {
            cambiados.push("due_at");
        }
        if n_wake != wake_origen.as_deref() {
            cambiados.push("wake_origin");
        }
        if cambiados.is_empty() {
            return Ok(ResultadoActualizacion {
                actualizada: false,
                vector_cambiado: false,
                campos_cambiados: cambiados,
            });
        }
        if trigger_cambia {
            let Some(v) = vector_nuevo else {
                return Err(ErrorAlmacen::regla(
                    "updatePending: falta el vector del trigger nuevo",
                ));
            };
            t.validar_vector(Espacio::Trigger, Some(id), v)?;
        }
        let hash = hash_de_pendiente(n_trigger, n_leccion, n_wake, wake_sesion.as_deref());
        c.preparar(ACTUALIZAR_PENDIENTE)?.ejecutar(&[
            &n_trigger,
            &n_leccion,
            &n_cue,
            &n_due.map(NumeroJs::from),
            &n_wake,
            &hash,
            &ahora_de(t),
            &NumeroJs::from(id),
        ])?;
        if let (true, Some(v)) = (trigger_cambia, vector_nuevo) {
            t.poner_vector(Espacio::Trigger, id, v)?;
        }
        Ok(ResultadoActualizacion {
            actualizada: true,
            vector_cambiado: trigger_cambia,
            campos_cambiados: cambiados,
        })
    })
}

/// Acciones pendientes ACTIVAS por prioridad: vencidas (la más atrasada arriba), con plazo futuro
/// (la más próxima arriba) y por evento (recientes primero). Con `ambito`, las de ESE proyecto y
/// las globales (sin proyecto): las globales «que no se olviden» afloran en cualquier proyecto.
///
/// El filtro de proyecto va FUERA del SQL y por clave de casado (fix 2026-07-27 de Node): casar
/// `project_scope = ?` literal escondía una pendiente guardada como «SUGO-IA» al listar «sugo-ia».
/// Mantiene el orden que ya dio SQL y reutiliza la fuente única de la clave.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn listar_pendientes(
    l: &Lectura<'_>,
    ambito: Option<&str>,
    ahora: i64,
) -> Result<Vec<Pendiente>, ErrorAlmacen> {
    let sql = if tiene_vida_de_pendientes(l.conexion())? {
        LISTAR_PENDIENTES
    } else {
        LISTAR_PENDIENTES_SIN_ESTADO
    };
    let filas = l
        .conexion()
        .preparar(sql)?
        .filas(&[&NumeroJs::from(ahora)], Pendiente::de_fila)?;
    // `if (!projectScope) return rows`: sin ámbito o con cadena vacía, todas.
    let Some(ambito) = ambito.filter(|a| !a.is_empty()) else {
        return Ok(filas);
    };
    let clave = leer_nombres(l)?.clave_vigente(Some(ambito));
    Ok(filas
        .into_iter()
        .filter(|f| {
            f.project_scope.is_none() || clave_de_ambito(f.project_scope.as_deref()) == clave
        })
        .collect())
}

/// Pendientes con hora ya vencidas (`duePending`), la más atrasada primero.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn pendientes_vencidas(
    l: &Lectura<'_>,
    ahora: i64,
) -> Result<Vec<PendienteVencida>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(VENCIDAS)?
        .filas(&[&NumeroJs::from(ahora)], PendienteVencida::de_fila)?)
}

/// Próxima pendiente que despierta (`nextWake`); con `despues_de`, solo las de `due_at`
/// ESTRICTAMENTE posterior (para que el reloj no se rearme en bucle contra una fila ya vencida
/// que no pudo entregar).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn proximo_despertar(
    l: &Lectura<'_>,
    despues_de: Option<i64>,
) -> Result<Option<Despertar>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(PROXIMO_DESPERTAR)?
        .una(&[&despues_de.map(NumeroJs::from)], Despertar::de_fila)?)
}

/// Despertares ya vencidos (`dueWakes`), el más atrasado primero.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn despertares_vencidos(
    l: &Lectura<'_>,
    ahora: i64,
) -> Result<Vec<PendienteVencida>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(DESPERTARES_VENCIDOS)?
        .filas(&[&NumeroJs::from(ahora)], PendienteVencida::de_fila)?)
}

/// La fila viva de origen `limite` de una sesión (`wakeLimiteDe`).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn limite_de_sesion(
    l: &Lectura<'_>,
    sesion: &str,
) -> Result<Option<LimiteDespertar>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(LIMITE_DE_SESION)?
        .una(&[&sesion], LimiteDespertar::de_fila)?)
}

/// Datos de [`fijar_limite`].
#[derive(Debug, Clone)]
pub struct FijarLimite<'a> {
    /// Sesión que se despertará.
    pub sesion: &'a str,
    /// Instante del límite (ms epoch).
    pub due_at: i64,
    /// Ámbito de proyecto.
    pub project_scope: Option<&'a str>,
    /// Texto corto (trigger, hasta 150).
    pub accion: &'a str,
    /// Detalle (lesson, hasta 500).
    pub detalle: Option<&'a str>,
}

/// Garantiza COMO MUCHO UNA fila viva de origen `limite` por sesión (`upsertWakeLimite`): si ya hay
/// una solo se mueve su hora y su detalle (el trigger es el mismo y no se reembebe); si no, se
/// inserta como pendiente `time` con despertar `limite`, para lo que hace falta `vector` (el
/// embebido de `accion`, calculado por el llamador antes de entrar al cerrojo).
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si hay que insertar y falta `vector` o no es válido; también si falla
/// la lectura o la escritura en SQLite.
pub fn fijar_limite(
    t: &mut Transaccion<'_>,
    d: &FijarLimite<'_>,
    vector: Option<&[f32]>,
) -> Result<ResultadoCreacion, ErrorAlmacen> {
    let viva = limite_de_sesion(&t.lectura(), d.sesion)?;
    if let Some(viva) = viva {
        let leccion = match d.detalle {
            Some(x) if !recortar_js(x).is_empty() => x,
            _ => viva.trigger.as_str(),
        };
        let hash = hash_de_pendiente(&viva.trigger, leccion, Some("limite"), Some(d.sesion));
        t.conexion().preparar(MOVER_LIMITE)?.ejecutar(&[
            &NumeroJs::from(d.due_at),
            &leccion,
            &hash,
            &ahora_de(t),
            &NumeroJs::from(viva.id),
        ])?;
        return Ok(ResultadoCreacion {
            id: viva.id,
            creada: false,
        });
    }
    let Some(vector) = vector else {
        return Err(ErrorAlmacen::regla(
            "upsertWakeLimite: falta el vector del trigger de la fila nueva",
        ));
    };
    insertar_pendiente(
        t,
        &NuevaPendiente {
            trigger: d.accion,
            lesson: d.detalle,
            cue_kind: "time",
            due_at: Some(d.due_at),
            project_scope: d.project_scope,
            wake_origin: Some("limite"),
            wake_session: Some(d.sesion),
            vector,
            ..NuevaPendiente::default()
        },
    )
}

/// Quita el despertar de una pendiente (`clearWake`): sigue siendo una pendiente normal que aflora
/// por el latido del prompt. Un toque de usuario se entrega UNA sola vez.
///
/// El hash se recalcula en el MISMO acto con [`hash_de_pendiente`]: la fórmula de «límite» lleva la
/// sesión y, sin ese despertar, la fila ya no es de esa fórmula; dejarla así hacía que `repair` la
/// «arreglara» después. Si el hash normal ya es de otra pendiente (UNIQUE), no se pierde nada: el
/// despertar se quita igualmente y el hash queda como estaba, igual que `migrar_hashes_legacy`, que
/// deja el duplicado real a decisión humana.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura o la escritura en SQLite (la colisión de hash no lo es).
pub fn limpiar_despertar(t: &mut Transaccion<'_>, id: IdMemoria) -> Result<(), ErrorAlmacen> {
    let fila = t
        .conexion()
        .preparar(PENDIENTE_ACTUAL)?
        .una(&[&NumeroJs::from(id)], |f| {
            Ok((f.texto(0)?.to_owned(), f.texto(1)?.to_owned()))
        })?;
    t.conexion()
        .preparar(LIMPIAR_DESPERTAR)?
        .ejecutar(&[&NumeroJs::from(id)])?;
    // Sin fila de pendiente no hay hash que recalcular (el UPDATE de arriba no tocó nada).
    let Some((trigger, leccion)) = fila else {
        return Ok(());
    };
    let hash = hash_de_pendiente(&trigger, &leccion, None, None);
    // El punto de guardado deshace solo este UPDATE si choca con el UNIQUE, sin llevarse el
    // despertar ya quitado.
    match t.anidada(|t| {
        Ok(t.conexion()
            .preparar(PONER_HASH)?
            .ejecutar(&[&hash.as_str(), &id])?)
    }) {
        Ok(_) => Ok(()),
        Err(e) if e.es_violacion_unica() => Ok(()),
        Err(e) => Err(e),
    }
}
