//! Memorias: alta, cambio, baja y lecturas (`SparkStore.js`, la mitad del CRUD).
//!
//! Qué cambia frente a Node (catálogo DA de la especificación §9.2):
//! - DA-3 (F-1): [`borrar`] deja que la cascada del esquema se lleve los DOS vectores; Node solo
//!   borraba el de trigger y dejaba huérfano el de lesson.
//! - DA-5 (F-7): los vectores se validan al escribir (dimensión, finitos, norma > 0, tipo
//!   embebible) con un error tipado; Node se saltaba en silencio un vector de lesson de otra
//!   dimensión y dejaba entrar el vector nulo.
//! - DA-6 (F-6): [`cambiar`] con un vector nuevo CREA el vector de la memoria que no lo tenía;
//!   Node hacía un `UPDATE` que cambiaba 0 filas en silencio.
//!
//! Lo demás se iguala: mismos mensajes de error, mismo orden de comprobaciones y mismos valores
//! ligados (los `Number` de JavaScript van como `REAL`, §3.8).
//! - [`alta`] escribe `type = 'memory'`. Node lo dejaba NULL y lo normalizaba en cada
//!   apertura; aquí el dato nace limpio en su dueño y la migración normaliza lo heredado
//!   (`esquema::arreglos`), así que base nueva y base migrada guardan lo mismo. Los diferenciales
//!   que congelan la huella de `memories` aceptan esa única diferencia con
//!   `almacen::diferencial::emulacion`.
//! - [`reembeber`] sustituye los vectores sin tocar la fila. El reindexado de Node pasaba
//!   por `updateMemory`, que reescribía `updated_at` y `content_hash`: tras reindexar, el orden por
//!   `updated_at` de los listados dejaba de reflejar la última edición real.
//!
//! Puerta pública: [`alta`], [`cambiar`], [`borrar`], [`reembeber`], [`poner_vector_leccion`],
//! [`poner_vector_faltante`], [`por_id`], [`por_id_ligera`], [`por_hash`], [`listar_por_tipo`],
//! [`cobertura_leccion`], [`contar_filas`], [`hash_de_contenido`] y los tipos de entrada y salida.

use super::grafo::poner_entidades;
use super::id::IdMemoria;
use super::modelo::{
    columnas_memoria, tipos_sin_lesson_sql, CampoFila, Memoria, MemoriaLigera, TIPO_PENDIENTE,
    TIPO_RELEVO,
};
use super::nombres_proyecto::nombre_vigente;
use super::pendientes::handoff::hash_de_handoff;
use super::pendientes::hash_de_pendiente;
use super::sqlite::{Conexion, NumeroJs};
use super::transaccion::{Lectura, Transaccion};
use super::uso::riqueza_interaccion;
use super::Espacio;
use crate::cifra::{hex_codificar, sha256};
use crate::compat_js::redondear_js;
use crate::error::ErrorAlmacen;

/// Valor por defecto de `importance` en el alta (`SparkStore.js:210`).
const IMPORTANCIA_POR_DEFECTO: f64 = 0.5;
/// Valor por defecto de `volatility` en el alta (`SparkStore.js:211`).
const VOLATILIDAD_POR_DEFECTO: f64 = 0.3;

/// Desempate `id ASC` en TODA consulta que ordena por fecha (aquí, `estadisticas`, `handoff`,
/// `pendientes`, `colmena`, `contradicciones`, `cosecha`): dos filas del mismo milisegundo
/// empatan y SQLite no garantiza su orden. Se fija el que Node muestra en los diferenciales
/// (rowid ascendente, también dentro de un `DESC`) para que el empate sea determinista sin
/// divergir de Node; `id DESC` rompería `colmena` y `estadisticas` frente a su oráculo.
/// Todas las memorias de un tipo (también las supersedidas), recientes primero: el
/// `SELECT * FROM memories WHERE type = ? ORDER BY updated_at DESC` de `bin/init.js`.
const LISTAR_POR_TIPO_TODAS: &str = concat!(
    "SELECT ",
    columnas_memoria!(),
    " FROM memories WHERE type = ?1 ORDER BY updated_at DESC, id ASC"
);
/// SparkStore.getById / findByHash / listByType: `SELECT *` de Node, con la lista explícita.
const POR_ID: &str = concat!(
    "SELECT ",
    columnas_memoria!(),
    " FROM memories WHERE id = ?1"
);
const POR_HASH: &str = concat!(
    "SELECT ",
    columnas_memoria!(),
    " FROM memories WHERE content_hash = ?1"
);
const LISTAR_POR_TIPO: &str = concat!(
    "SELECT ",
    columnas_memoria!(),
    " FROM memories WHERE type = ?1 AND superseded_by IS NULL ORDER BY updated_at DESC, id ASC"
);
/// SparkStore.getMemoryById (`SparkStore.js:79`).
const POR_ID_LIGERA: &str = "SELECT id, project_scope, sector, topic, trigger, lesson, evidence, source_path, content_hash, type, created_at, updated_at, superseded_by, superseded_at, supersede_reason FROM memories WHERE id = ?1";
/// SparkStore.insertMemory, deduplicación por contenido (`SparkStore.js:177`).
const ID_POR_HASH: &str = "SELECT id FROM memories WHERE content_hash = ?1";
/// SparkStore.insertMemory, el INSERT (`SparkStore.js:183`), con `type = 'memory'` (ver la
/// cabecera): una memoria del alta nunca nace con el tipo NULL.
const INSERTAR: &str = "INSERT INTO memories (project_scope, sector, topic, trigger, lesson, evidence, source_path, origin, anchor, content_hash, created_at, updated_at, generated_by_model, generated_by_client, generated_by_version, generated_by_provider, importance, volatility, interaction_richness, visibility, type) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, 'memory')";
/// SparkStore.updateMemory, lectura del contenido actual (`SparkStore.js:272`).
/// Trae también las columnas de las que depende el hash del tipo de la fila ([`hash_que_toca`]).
const CONTENIDO_ACTUAL: &str = "SELECT trigger, lesson, type, project_scope, wake_origin, wake_session FROM memories WHERE id = ?1";
/// SparkStore.updateMemory, el UPDATE (`SparkStore.js:285`). Node lo construye con un `format!`
/// por los campos presentes; aquí es una sentencia fija con una pareja (¿presente?, valor) por
/// campo, que da el mismo efecto sin construir SQL (§3.5): `CASE WHEN ?flag THEN ?valor ELSE
/// columna END` deja la columna intacta si el campo no viene y la pone a NULL si viene nulo.
const ACTUALIZAR: &str = "UPDATE memories SET project_scope = CASE WHEN ?1 THEN ?2 ELSE project_scope END, sector = CASE WHEN ?3 THEN ?4 ELSE sector END, topic = CASE WHEN ?5 THEN ?6 ELSE topic END, trigger = CASE WHEN ?7 THEN ?8 ELSE trigger END, lesson = CASE WHEN ?9 THEN ?10 ELSE lesson END, evidence = CASE WHEN ?11 THEN ?12 ELSE evidence END, source_path = CASE WHEN ?13 THEN ?14 ELSE source_path END, content_hash = ?15, updated_at = ?16 WHERE id = ?17";
/// SparkStore.deleteMemory (`SparkStore.js:325`). Los vectores, entidades y aristas caen por la
/// cascada del esquema.
const BORRAR: &str = "DELETE FROM memories WHERE id = ?1";
/// SparkStore.insertMissingVector (`SparkStore.js:377`): ¿ya hay vector de trigger?
const HAY_VECTOR_TRIGGER: &str = "SELECT 1 FROM memory_vectors_trigger WHERE memory_id = ?1";
/// SparkStore.checkLessonVectorStatus (`SparkStore.js:390-391`).
const TOTAL_MEMORIAS: &str = "SELECT COUNT(*) FROM memories";
/// `repair.js:76-81`: el contenido y el hash de todas las filas, y la migración de una.
/// Además del contenido trae lo que decide la fórmula de cada tipo ([`hash_que_toca`]).
const CONTENIDO_Y_HASH: &str = "SELECT id, trigger, lesson, content_hash, type, project_scope, wake_origin, wake_session FROM memories";
pub(super) const PONER_HASH: &str = "UPDATE memories SET content_hash = ?1 WHERE id = ?2";
const TOTAL_VECTORES_LESSON: &str = "SELECT COUNT(*) FROM memory_vectors_lesson";
/// Vectores de lesson cuya memoria debe llevarlo: el numerador que casa con [`TOTAL_CON_LESSON`].
/// Se cruza con `memories` porque un vector puede colgar de una fila que no debería tenerlo (o de
/// ninguna, el huérfano de Node).
const TOTAL_VECTORES_CON_LESSON: &str = concat!(
    "SELECT COUNT(*) FROM memory_vectors_lesson v JOIN memories m ON m.id = v.memory_id WHERE COALESCE(m.type, 'memory') NOT IN ",
    tipos_sin_lesson_sql!()
);
/// Filas que DEBEN llevar vector de lesson: todas menos los tipos que no lo llevan
/// (`TIPOS_SIN_LESSON` de `modelo`, su único dueño). Las pendientes llevan trigger pero no lesson:
/// contarlas aquí hacía que el doctor las diera por «sin lesson» y no llegase nunca al 100 %.
const TOTAL_CON_LESSON: &str = concat!(
    "SELECT COUNT(*) FROM memories WHERE COALESCE(type, 'memory') NOT IN ",
    tipos_sin_lesson_sql!()
);

/// Id de la fila de `memories` con ese `content_hash`, si la hay: la búsqueda que decide si un
/// alta es duplicada.
///
/// Único dueño de esta consulta (auditoría 09/12, M4-15 b): la usan el alta de memorias y las de
/// preferencias y pendientes (`pendientes.rs`), que antes llevaban su propia copia.
///
/// # Errors
/// El de SQLite al leer, o una celda de id que no es un id de memoria (base corrupta).
pub(crate) fn id_por_hash(c: &Conexion, hash: &str) -> Result<Option<IdMemoria>, ErrorAlmacen> {
    Ok(c.preparar(ID_POR_HASH)?
        .una(&[&hash], |f| IdMemoria::leer(f, 0))?)
}

/// Hash de identidad de contenido: SHA-256 de `trigger`, `"\n---LESSON---\n"` y `lesson`
/// (`SparkStore.computeContentHash`). `content_hash` es UNIQUE: reinsertar el mismo contenido
/// devuelve la existente.
pub fn hash_de_contenido(trigger: &str, lesson: &str) -> String {
    let mut datos = Vec::with_capacity(trigger.len() + lesson.len() + 15);
    datos.extend_from_slice(trigger.as_bytes());
    datos.extend_from_slice(b"\n---LESSON---\n");
    datos.extend_from_slice(lesson.as_bytes());
    hex_codificar(&sha256(&datos))
}

/// Datos de una memoria nueva (`payload` de `insertMemory`). `vector` es el del trigger (ya
/// embebido; obligatorio) y `vector_leccion` el de la lesson (opcional).
#[derive(Debug, Clone, Default)]
pub struct NuevaMemoria {
    /// Texto que dispara el recuerdo; se embebe.
    pub trigger: String,
    /// Regla o aprendizaje asociado.
    pub lesson: String,
    /// Caso real que respalda la lesson.
    pub evidence: Option<String>,
    /// Sector de la memoria.
    pub sector: Option<String>,
    /// Topic de la memoria.
    pub topic: Option<String>,
    /// Ámbito de proyecto.
    pub project_scope: Option<String>,
    /// Ruta de la fuente de la que procede.
    pub source_path: Option<String>,
    /// Origen de captura (cliente, investigación externa...).
    pub origin: Option<String>,
    /// Ancla de la memoria (columna `anchor`); el almacén la guarda sin interpretarla.
    pub anchor: Option<String>,
    /// Modelo que propuso la memoria.
    pub generated_by_model: Option<String>,
    /// Cliente MCP de origen.
    pub generated_by_client: Option<String>,
    /// Versión del cliente de origen.
    pub generated_by_version: Option<String>,
    /// Proveedor del modelo.
    pub generated_by_provider: Option<String>,
    /// En `[0, 1]`; sin valor, 0,5.
    pub importance: Option<f64>,
    /// En `[0, 1]`; sin valor, 0,3.
    pub volatility: Option<f64>,
    /// `team` o `private`; sin valor, `team` (open-by-default, decisión del dueño 2026-07-07).
    pub visibility: Option<String>,
    /// Entidades salientes en forma de display.
    pub entidades: Vec<String>,
    /// Vector del trigger, ya embebido.
    pub vector: Vec<f32>,
    /// Vector de la lesson, si se calculó.
    pub vector_leccion: Option<Vec<f32>>,
}

/// Lo que devolvía `insertMemory`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResultadoAlta {
    /// Identificador de la memoria insertada o de la ya existente.
    pub id: IdMemoria,
    /// Ya existía una memoria con ese contenido: no se escribió nada.
    pub duplicada: bool,
}

/// Campos editables de una memoria. `None` = no tocar; `Some(None)` = poner NULL; `Some(Some(v))`
/// = poner `v` (el contrato de `Object.entries(fields)` de Node: una clave presente con `null`
/// anula la columna). Los campos NOT NULL (`trigger`, `lesson`) rechazan el NULL en SQLite.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CamposEditables {
    /// Ámbito de proyecto.
    pub project_scope: Option<Option<String>>,
    /// Sector.
    pub sector: Option<Option<String>>,
    /// Topic.
    pub topic: Option<Option<String>>,
    /// Trigger (no admite NULL).
    pub trigger: Option<Option<String>>,
    /// Lesson (no admite NULL).
    pub lesson: Option<Option<String>>,
    /// Evidence.
    pub evidence: Option<Option<String>>,
    /// Ruta de la fuente.
    pub source_path: Option<Option<String>>,
}

impl CamposEditables {
    fn alguno(&self) -> bool {
        self.project_scope.is_some()
            || self.sector.is_some()
            || self.topic.is_some()
            || self.trigger.is_some()
            || self.lesson.is_some()
            || self.evidence.is_some()
            || self.source_path.is_some()
    }
}

/// Cobertura del espacio de vectores de lesson (`checkLessonVectorStatus`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cobertura {
    /// Memorias existentes.
    pub total_memorias: i64,
    /// Filas de `memory_vectors_lesson` (todas, también las de filas no embebibles y las huérfanas: es lo que cuenta Node).
    pub vectores_lesson: i64,
    /// Entero entre 0 y 100 como `Math.round`; 0 con el corpus vacío. Sobre TODAS las filas, como
    /// Node: es lo que compara la prueba diferencial; el doctor enseña [`Self::porcentaje_con_lesson`].
    pub porcentaje: f64,
    /// De [`Self::vectores_lesson`], los que cuelgan de una fila que debe llevarlo: el numerador que
    /// casa con [`Self::total_con_lesson`] (nunca lo supera). Una base heredada puede traer vectores
    /// de preferencias, relevos o pendientes, y contarlos sacaba la cifra del doctor de 100 %.
    pub vectores_con_lesson: i64,
    /// Filas que deben tener vector de lesson (`modelo::TIPOS_SIN_LESSON` marca las que no:
    /// preferencias, relevos y pendientes). Es el denominador de la cifra «lesson N/M» del doctor:
    /// dividir por filas que nunca llevan vector hacía parecer incompleta una cobertura que no lo
    /// está.
    pub total_con_lesson: i64,
    /// Como [`Self::porcentaje`], pero sobre [`Self::total_con_lesson`]; 0 si no hay ninguna.
    pub porcentaje_con_lesson: f64,
}

/// Memoria por id, con todas las columnas (`getById`).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn por_id(l: &Lectura<'_>, id: IdMemoria) -> Result<Option<Memoria>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(POR_ID)?
        .una(&[&NumeroJs::from(id)], Memoria::de_fila)?)
}

/// Memoria por id en su vista ligera (`getMemoryById`).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn por_id_ligera(
    l: &Lectura<'_>,
    id: IdMemoria,
) -> Result<Option<MemoriaLigera>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(POR_ID_LIGERA)?
        .una(&[&NumeroJs::from(id)], MemoriaLigera::de_fila)?)
}

/// Memoria por su `content_hash` (`findByHash`).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn por_hash(l: &Lectura<'_>, hash: &str) -> Result<Option<Memoria>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(POR_HASH)?
        .una(&[&hash], Memoria::de_fila)?)
}

/// Memorias activas de un tipo, recientes primero (`listByType`).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn listar_por_tipo(l: &Lectura<'_>, tipo: &str) -> Result<Vec<Memoria>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(LISTAR_POR_TIPO)?
        .filas(&[&tipo], Memoria::de_fila)?)
}

/// Memorias de un tipo INCLUIDAS las supersedidas, recientes primero (lo que lista `bin/init.js`).
/// Distinta de [`listar_por_tipo`] (`listByType`, solo activas): son dos reglas de Node.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn listar_por_tipo_todas(l: &Lectura<'_>, tipo: &str) -> Result<Vec<Memoria>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(LISTAR_POR_TIPO_TODAS)?
        .filas(&[&tipo], Memoria::de_fila)?)
}

/// ¿Queda `x` fuera de `[0, 1]`, el rango de `importance` y `volatility`? Un NaN queda fuera.
/// Único dueño de la regla (M4-13): la usan el alta y la validación previa de la herramienta
/// `remember` (`herramientas::captura::alta`), que decide con ella qué error sale primero.
pub(crate) fn fuera_de_unidad(x: f64) -> bool {
    !(0.0..=1.0).contains(&x)
}

/// Error de `importance` o `volatility` fuera de `[0, 1]` (`insertMemory: <campo>=<valor> fuera de
/// [0, 1]`). Público porque la herramienta `remember` rechaza con él un valor que ni siquiera es un
/// número (Node lo escribe con `String(valor)`): el mensaje tiene un solo dueño.
pub fn fuera_de_rango(campo: &str, valor_como_texto: &str) -> ErrorAlmacen {
    ErrorAlmacen::regla(format!(
        "insertMemory: {campo}={valor_como_texto} fuera de [0, 1]"
    ))
}

/// Inserta una memoria con sus vectores y entidades en un solo punto de guardado
/// (`insertMemory`). Idempotente por contenido: si ya existe devuelve la existente sin escribir.
///
/// El orden de las comprobaciones es el de Node (trigger, lesson, vector, rangos, visibilidad) para
/// que, con varios errores a la vez, salga el mismo primero.
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si el trigger o la lección no son válidos, el vector no cumple la
/// dimensión o es no finito, algún campo numérico está fuera de rango o la visibilidad no es
/// admitida; también si falla SQLite. Nada queda a medias.
pub fn alta(t: &mut Transaccion<'_>, m: &NuevaMemoria) -> Result<ResultadoAlta, ErrorAlmacen> {
    if m.trigger.is_empty() {
        return Err(ErrorAlmacen::regla(
            "insertMemory: trigger es obligatorio (string)",
        ));
    }
    if m.lesson.is_empty() {
        return Err(ErrorAlmacen::regla(
            "insertMemory: lesson es obligatorio (string)",
        ));
    }
    t.validar_vector(Espacio::Trigger, None, &m.vector)?;
    // CAUSA RAÍZ (auditoría 09/12, M4-13): `x < 0 || x > 1`, como en JS, dejaba pasar un NaN, que
    // SQLite guarda como NULL y la columna rechazaba con un error de restricción opaco. El rango
    // cerrado rechaza también el NaN con el error de dominio (desde JSON no puede llegar uno: no
    // cambia nada de lo que Node aceptaba).
    for (campo, valor) in [("importance", m.importance), ("volatility", m.volatility)] {
        if let Some(x) = valor {
            if fuera_de_unidad(x) {
                return Err(fuera_de_rango(campo, &crate::json::numero_a_texto(x)));
            }
        }
    }
    if let Some(v) = &m.visibility {
        if v != "team" && v != "private" {
            return Err(ErrorAlmacen::regla(format!(
                "insertMemory: visibility={v} inválida (debe ser 'team' o 'private')"
            )));
        }
    }
    let ahora = NumeroJs::from(t.lectura().ahora());
    let hash = hash_de_contenido(&m.trigger, &m.lesson);

    t.anidada(|t| {
        let c = t.conexion();
        if let Some(id) = id_por_hash(c, &hash)? {
            return Ok(ResultadoAlta {
                id,
                duplicada: true,
            });
        }
        let ambito = nombre_vigente(&t.lectura(), m.project_scope.as_deref())?;
        c.preparar(INSERTAR)?.ejecutar(&[
            &ambito,
            &m.sector,
            &m.topic,
            &m.trigger,
            &m.lesson,
            &m.evidence,
            &m.source_path,
            &m.origin,
            &m.anchor,
            &hash,
            &ahora,
            &ahora,
            &m.generated_by_model,
            &m.generated_by_client,
            &m.generated_by_version,
            &m.generated_by_provider,
            &NumeroJs(m.importance.unwrap_or(IMPORTANCIA_POR_DEFECTO)),
            &NumeroJs(m.volatility.unwrap_or(VOLATILIDAD_POR_DEFECTO)),
            // Una memoria nueva no tiene marcas ni exposiciones: 0,5 exacto (`interactionRichness(0, 0)`,
            // `embedding-helpers.js:115`), por la MISMA fórmula que la recalcula después.
            &NumeroJs(riqueza_interaccion(0.0, 0.0)),
            // Open-by-default: se fija EXPLÍCITO y no se delega al DEFAULT de la columna, porque
            // las bases migradas por Node 3.13.0 tienen `visibility` nullable sin default `team`
            // y un INSERT sin la columna entraría NULL (que el gate de colmena lee como privado).
            &m.visibility.as_deref().unwrap_or("team"),
        ])?;
        let id = IdMemoria::ultimo_insertado(c)?;
        t.poner_vector(Espacio::Trigger, id, &m.vector)?;
        // DA-5: Node se saltaba en silencio un vector de lesson de otra dimensión (F-7).
        if let Some(v) = &m.vector_leccion {
            t.poner_vector(Espacio::Lesson, id, v)?;
        }
        if !m.entidades.is_empty() {
            poner_entidades(t, id, &m.entidades, false)?;
        }
        Ok(ResultadoAlta {
            id,
            duplicada: false,
        })
    })
}

/// Edita campos de una memoria (`updateMemory`): recalcula `content_hash` si cambia el contenido,
/// pone `updated_at` y, si se dan, actualiza los vectores de trigger y lesson. Devuelve `false`
/// sin tocar nada cuando no hay campos ni vectores que cambiar.
///
/// DA-6: un vector nuevo CREA el de una memoria que no lo tenía (Node cambiaba 0 filas).
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si la memoria no existe o un vector no cumple la dimensión; también si
/// falla la escritura en SQLite.
pub fn cambiar(
    t: &mut Transaccion<'_>,
    id: IdMemoria,
    campos: &CamposEditables,
    vector: Option<&[f32]>,
    vector_leccion: Option<&[f32]>,
) -> Result<bool, ErrorAlmacen> {
    if !campos.alguno() && vector.is_none() && vector_leccion.is_none() {
        return Ok(false);
    }
    let ahora = NumeroJs::from(t.lectura().ahora());
    t.anidada(|t| {
        let c = t.conexion();
        let id_js = NumeroJs::from(id);
        let (trigger, lesson, mut formula) = c
            .preparar(CONTENIDO_ACTUAL)?
            .una(&[&id_js], |f| {
                Ok((
                    f.texto(0)?.to_owned(),
                    f.texto(1)?.to_owned(),
                    FormulaDeHash {
                        tipo: Option::<String>::leer(f, 2)?,
                        project_scope: Option::<String>::leer(f, 3)?,
                        wake_origin: Option::<String>::leer(f, 4)?,
                        wake_session: Option::<String>::leer(f, 5)?,
                    },
                ))
            })?
            .ok_or_else(|| ErrorAlmacen::regla(format!("updateMemory: id {id} no existe")))?;
        // `fields.trigger ?? current.trigger`: un NULL explícito también cae al actual (y luego
        // SQLite rechaza el NULL en la columna NOT NULL, como en Node).
        let nuevo_trigger = campos
            .trigger
            .as_ref()
            .and_then(Option::as_deref)
            .unwrap_or(&trigger);
        let nueva_leccion = campos
            .lesson
            .as_ref()
            .and_then(Option::as_deref)
            .unwrap_or(&lesson);
        // Mismo dueño que la migración: editar un relevo o una pendiente con la fórmula canónica
        // dejaría un hash que `repair` volvería a cambiar. El ámbito cuenta con su valor NUEVO.
        // Un relevo conserva el nombre que se le dé: su hueco y su huella van por nombre.
        let ambito = match &campos.project_scope {
            Some(pedido) if formula.tipo.as_deref() != Some(TIPO_RELEVO) => {
                Some(nombre_vigente(&t.lectura(), pedido.as_deref())?)
            }
            otro => otro.clone(),
        };
        if let Some(nuevo) = &ambito {
            formula.project_scope.clone_from(nuevo);
        }
        let hash = hash_que_toca(nuevo_trigger, nueva_leccion, &formula);
        let (a, b) = par(&ambito);
        let (d, e) = par(&campos.sector);
        let (f, g) = par(&campos.topic);
        let (h, i) = par(&campos.trigger);
        let (j, k) = par(&campos.lesson);
        let (m, n) = par(&campos.evidence);
        let (o, p) = par(&campos.source_path);
        c.preparar(ACTUALIZAR)?.ejecutar(&[
            &a, &b, &d, &e, &f, &g, &h, &i, &j, &k, &m, &n, &o, &p, &hash, &ahora, &id_js,
        ])?;
        if let Some(v) = vector {
            t.poner_vector(Espacio::Trigger, id, v)?;
        }
        if let Some(v) = vector_leccion {
            t.poner_vector(Espacio::Lesson, id, v)?;
        }
        Ok(true)
    })
}

/// (¿presente?, valor) de un campo editable, para las parejas de [`ACTUALIZAR`].
fn par(campo: &Option<Option<String>>) -> (i64, Option<&str>) {
    (
        i64::from(campo.is_some()),
        campo.as_ref().and_then(Option::as_deref),
    )
}

/// Borra una memoria (`deleteMemory`). Idempotente: un id inexistente devuelve `false`. La
/// cascada del esquema se lleva vectores, entidades y aristas; aquí solo se anota para el índice
/// en memoria. Es el ÚNICO camino de borrado de memorias (coherencia de la copia de vectores).
///
/// DA-3 (F-1): Node borraba `memories_vec` pero no `memories_lesson_vec`, y dejaba huérfano el
/// vector de lesson (87 en la copia real); el recall dual los contaba entre sus vecinos.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla el borrado en SQLite.
pub fn borrar(t: &mut Transaccion<'_>, id: IdMemoria) -> Result<bool, ErrorAlmacen> {
    let borradas = t
        .conexion()
        .preparar(BORRAR)?
        .ejecutar(&[&NumeroJs::from(id)])?;
    if borradas > 0 {
        t.anotar_baja(id);
    }
    Ok(borradas > 0)
}

/// Sustituye los vectores de una memoria (el de trigger y, si su tipo lo lleva, el de lesson) sin tocar su fila: ni
/// fechas, ni `content_hash`, ni contadores. Es la escritura del reindexado, que cambia el espacio
/// de vectores del corpus y no el contenido de ninguna memoria (ver la cabecera). Va en un
/// punto de guardado: si el segundo vector falla, el primero no queda a medias.
///
/// # Errors
///
/// [`ErrorAlmacen`] si la memoria no existe o no es embebible, `leccion` viene para un tipo que no la lleva, algún vector no cumple la dimensión
/// o es no finito, o falla SQLite.
pub fn reembeber(
    t: &mut Transaccion<'_>,
    id: IdMemoria,
    trigger: &[f32],
    leccion: Option<&[f32]>,
) -> Result<(), ErrorAlmacen> {
    t.anidada(|t| {
        t.poner_vector(Espacio::Trigger, id, trigger)?;
        match leccion {
            Some(l) => t.poner_vector(Espacio::Lesson, id, l),
            // Sin vector que poner (tipo sin lesson): el heredado de un reindexado anterior se
            // retira, porque el espacio de lesson no debe conservar lo que su regla excluye.
            None => t.quitar_vector(Espacio::Lesson, id).map(|_| ()),
        }
    })
}

/// Pone o cambia el vector de lesson (`upsertLessonVector`). Idempotente. Node no comprobaba que la
/// memoria existiese (`vec0` no tiene clave ajena); aquí sí, y el error es el tipado de DA-5.
///
/// # Errors
///
/// [`ErrorAlmacen`] si la memoria no existe, el vector no cumple la dimensión o es no finito, o
/// falla SQLite.
pub fn poner_vector_leccion(
    t: &mut Transaccion<'_>,
    id: IdMemoria,
    v: &[f32],
) -> Result<(), ErrorAlmacen> {
    t.poner_vector(Espacio::Lesson, id, v)
}

/// Pone el vector de trigger SOLO si falta (`insertMissingVector`: reparación y backfill).
/// Devuelve `true` si lo insertó y `false` si ya existía (no toca el existente).
///
/// # Errors
///
/// [`ErrorAlmacen`] si la memoria no existe, el vector no cumple la dimensión o es no finito, o
/// falla SQLite.
pub fn poner_vector_faltante(
    t: &mut Transaccion<'_>,
    id: IdMemoria,
    v: &[f32],
) -> Result<bool, ErrorAlmacen> {
    let hay = t
        .conexion()
        .preparar(HAY_VECTOR_TRIGGER)?
        .una(&[&id], |f| f.entero(0))?
        .is_some();
    if hay {
        return Ok(false);
    }
    t.poner_vector(Espacio::Trigger, id, v)?;
    Ok(true)
}

/// Lo que encontró y arregló [`migrar_hashes_legacy`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HashesLegacy {
    /// Filas cuyo `content_hash` no es el canónico.
    pub detectados: usize,
    /// Filas migradas al canónico.
    pub arreglados: usize,
    /// Filas que no se pudieron migrar (otra fila ya tiene ese hash: duplicado REAL de contenido).
    pub duplicados: Vec<IdMemoria>,
}

/// Columnas, además de `trigger` y `lesson`, de las que depende el hash de una fila.
struct FormulaDeHash {
    tipo: Option<String>,
    project_scope: Option<String>,
    wake_origin: Option<String>,
    wake_session: Option<String>,
}

/// Único punto que dice qué `content_hash` le toca a una fila según su tipo. Invariante: cada tipo
/// con fórmula propia (relevo de sesión, pendiente) la tiene en su módulo dueño y la usan a la vez
/// su escritura y esta migración; si aquí se aplicara siempre la canónica, `repair` reescribiría
/// esos hashes y la siguiente escritura del tipo los volvería a cambiar, en bucle. Todas las
/// fórmulas se reconstruyen solo con columnas guardadas, así que ninguna fila queda sin cubrir.
fn hash_que_toca(trigger: &str, lesson: &str, f: &FormulaDeHash) -> String {
    match f.tipo.as_deref() {
        Some(TIPO_RELEVO) => hash_de_handoff(f.project_scope.as_deref(), trigger, lesson),
        Some(TIPO_PENDIENTE) => hash_de_pendiente(
            trigger,
            lesson,
            f.wake_origin.as_deref(),
            f.wake_session.as_deref(),
        ),
        _ => hash_de_contenido(trigger, lesson),
    }
}

/// Migra al hash que le toca a cada fila ([`hash_que_toca`]: el canónico [`hash_de_contenido`] o
/// la fórmula propia de su tipo) los `content_hash` que no lo son (`repair.js`,
/// paso 2). Causa raíz: `upsertPreference` hasheaba `trigger + lesson` SIN separador, así que la
/// columna UNIQUE llegó a tener dos esquemas y un `set_preference` con el mismo texto que una
/// preferencia ya corregida (hash canónico) no casaba y creaba un duplicado.
///
/// Mira TODAS las filas (también las supersedidas y las preferencias), como Node. Si otra fila ya
/// tiene el hash canónico, el `UPDATE` viola el UNIQUE: esa fila se informa y NO se toca
/// (resolver un duplicado real es decisión humana). Node atrapaba cualquier error del `UPDATE`;
/// aquí solo la violación de UNIQUE se informa como duplicado (cada `UPDATE` va en su punto de
/// guardado, que deshace solo esa fila) y cualquier otro error se propaga. Con `simulacro` solo
/// cuenta.
///
/// # Errors
/// Los de SQLite al leer las filas o al escribir un hash por una causa que no sea un duplicado.
pub fn migrar_hashes_legacy(
    t: &mut Transaccion<'_>,
    simulacro: bool,
) -> Result<HashesLegacy, ErrorAlmacen> {
    let rancias: Vec<(IdMemoria, String)> = t
        .conexion()
        .preparar(CONTENIDO_Y_HASH)?
        .filas(&[], |f| {
            Ok((
                IdMemoria::leer(f, 0)?,
                String::leer(f, 1)?,
                String::leer(f, 2)?,
                Option::<String>::leer(f, 3)?,
                FormulaDeHash {
                    tipo: Option::<String>::leer(f, 4)?,
                    project_scope: Option::<String>::leer(f, 5)?,
                    wake_origin: Option::<String>::leer(f, 6)?,
                    wake_session: Option::<String>::leer(f, 7)?,
                },
            ))
        })?
        .into_iter()
        .filter_map(|(id, trigger, lesson, hash, formula)| {
            let canonico = hash_que_toca(&trigger, &lesson, &formula);
            (hash.as_deref() != Some(canonico.as_str())).then_some((id, canonico))
        })
        .collect();
    let mut r = HashesLegacy {
        detectados: rancias.len(),
        ..HashesLegacy::default()
    };
    if simulacro {
        return Ok(r);
    }
    for (id, canonico) in rancias {
        let hecho = t.anidada(|t| {
            Ok(t.conexion()
                .preparar(PONER_HASH)?
                .ejecutar(&[&canonico.as_str(), &id])?)
        });
        // Causa raíz: antes cualquier error contaba como «duplicado» y un disco lleno o un fallo
        // de E/S se informaba como colisión de contenido. Solo la violación de UNIQUE lo es; el
        // resto se propaga y deshace la transacción entera.
        match hecho {
            Ok(_) => r.arreglados += 1,
            Err(e) if e.es_violacion_unica() => r.duplicados.push(id),
            Err(e) => return Err(e),
        }
    }
    Ok(r)
}

/// Filas de `memories`, de cualquier tipo y estado: la escala que usan la cobertura de lesson y la
/// coherencia de backend de `health` («corpus vacío» = ninguna fila).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn contar_filas(l: &Lectura<'_>) -> Result<i64, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(TOTAL_MEMORIAS)?
        .una(&[], |f| f.entero(0))?
        .unwrap_or(0))
}

/// Cobertura del espacio de lesson sobre el total de memorias (`checkLessonVectorStatus`).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn cobertura_leccion(l: &Lectura<'_>) -> Result<Cobertura, ErrorAlmacen> {
    let total = contar_filas(l)?;
    let con = l
        .conexion()
        .preparar(TOTAL_VECTORES_LESSON)?
        .una(&[], |f| f.entero(0))?
        .unwrap_or(0);
    let con_lesson = l
        .conexion()
        .preparar(TOTAL_CON_LESSON)?
        .una(&[], |f| f.entero(0))?
        .unwrap_or(0);
    let vectores_con_lesson = l
        .conexion()
        .preparar(TOTAL_VECTORES_CON_LESSON)?
        .una(&[], |f| f.entero(0))?
        .unwrap_or(0);
    let sobre = |num: i64, den: i64| {
        if den > 0 {
            redondear_js((num as f64 / den as f64) * 100.0)
        } else {
            0.0
        }
    };
    Ok(Cobertura {
        total_memorias: total,
        vectores_lesson: con,
        vectores_con_lesson,
        porcentaje: sobre(con, total),
        total_con_lesson: con_lesson,
        porcentaje_con_lesson: sobre(vectores_con_lesson, con_lesson),
    })
}
