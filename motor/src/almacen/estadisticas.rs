//! Inspección y estadísticas del corpus, de solo lectura: `Stats.js` (listado plano, agregados
//! globales y tasa-útil por origen), `topics.topicCounts`, `hive-share.shareCounts` y los
//! recuentos de integridad de `health.js`.
//!
//! Todo el cómputo pesado (`COUNT`, `SUM`, `AVG`, `GROUP BY`, `ROUND`, orden) lo resuelve SQLite
//! como en Node; aquí solo se redondea con el `Math.round(x * 100) / 100` de JavaScript y se
//! pliegan las filas a la forma de salida. Tipos de celda: un `SUM` o un `AVG` sobre cero filas es
//! NULL, no cero, y Node lo devuelve como `null`; por eso esos campos son `Option`.
//!
//! Cambios frente a Node (sin efecto observable en las salidas):
//! - Los `SELECT` con filtros opcionales de `listMemories` son UNA sentencia fija con una pareja
//!   (¿filtra?, valor) por filtro en vez del `WHERE` construido con `format!` (§3.5). La pareja
//!   hace falta (y no basta `?x IS NULL OR ...`) porque Node distingue «sin filtro» de «filtro
//!   cuyo argumento normalizado es NULL»: `topic = normalizeTopic('-')` es `topic = NULL`, que no
//!   casa con nada, y el listado sale vacío (`Stats.js:55`).
//! - Los recuentos de `health.js` que miraban `memories_vec` (sombra de `vec0`) miran
//!   `memory_vectors_trigger`, que es una tabla normal: el `NOT IN` y el `JOIN` funcionan igual.
//!
//! Puerta pública: [`listar_memorias`], [`FiltrosListado`], [`FilaListado`], [`estadisticas`],
//! [`Estadisticas`], [`utilidad_por_origen`], [`UtilidadPorOrigen`], [`contar_topics`],
//! [`conteo_de_compartidas`], [`Compartidas`], [`memorias_sin_vector`], [`memorias_a_reembeber`],
//! [`preferencias_con_vector`], [`contar_aristas`], y lo demás de `health`.

use super::memorias::contar_filas;
use super::modelo::{definir_fila, tipo_pendiente, tipo_preferencia, tipo_relevo, CampoFila};
use super::nombres_proyecto::nombre_vigente;
use super::pendientes::estado::{condiciones, texto_a_embeber};
use super::sqlite::NumeroJs;
use super::transaccion::Lectura;
use super::IdMemoria;
use crate::compat_js::{es_verdadero_js, iso_desde_ms, redondear_js};
use crate::error::{ErrorAlmacen, ErrorListado};
use crate::json::{objeto, Objeto, Valor as Json};
use crate::listado::LIMITE_PREDETERMINADO;
use crate::vocabulario::normalizar_topic;

/// Tipos transitorios que no son experiencia del corpus (`Stats.js:98`): las pendientes
/// (`prospective`, que se cuentan aparte) y el handoff (memoria de trabajo efímera). Se
/// excluyen de todos los agregados para no inflar «total de memorias».
macro_rules! no_pendiente {
    () => {
        concat!(
            "COALESCE(type,'memory') NOT IN ('",
            $crate::almacen::modelo::tipo_pendiente!(),
            "','",
            $crate::almacen::modelo::tipo_relevo!(),
            "')"
        )
    };
}

/// Memorias activas embebibles sin vector de trigger: una sola rendija para `health` (que las
/// cuenta) y `repair` (que las re-embebe), o el arreglo no casaría con el diagnóstico.
macro_rules! sin_vector {
    () => {
        concat!(
            "superseded_by IS NULL AND COALESCE(type,'memory') NOT IN ",
            $crate::almacen::modelo::tipos_no_embebibles_sql!(),
            " AND id NOT IN (SELECT memory_id FROM memory_vectors_trigger)"
        )
    };
}

/// Cuántas filas de cola larga de topics se enseñan sin `verbose` (`Stats.js:97`): la cola crece
/// con el corpus y la salida de `stats` aterriza como contexto de un cliente de ventana (#802).
const TOPICS_MAXIMOS: usize = 20;

/// `Stats.listMemories` (`Stats.js:70`). Parámetros: `?1`/`?2` sector, `?3`/`?4` topic,
/// `?5`/`?6` ámbito, `?7`/`?8` visibilidad, `?9`/`?10` tipo (cada pareja: ¿filtra?, valor);
/// `?11` supersedidas (0 = sin filtro, 1 = solo supersedidas, 2 = solo activas); `?12` límite y
/// `?13` desplazamiento. `sector` y `project_scope` se comparan por clave de casado (4.10.0: que
/// «Cosmética» y «cosmetica» no partan el listado en dos); `topic` por igualdad exacta, que es
/// indexable, porque tiene canon de escritura.
/// Desempate `id ASC` tras `updated_at` (ver `memorias.rs`).
const LISTAR: &str = "SELECT id, project_scope, sector, topic, trigger, lesson, evidence, source_path, created_at, updated_at, visibility, type, superseded_by, superseded_at, supersede_reason FROM memories WHERE (?1 = 0 OR engram_match_key(sector) = engram_match_key(?2)) AND (?3 = 0 OR topic = ?4) AND (?5 = 0 OR engram_match_key(project_scope) = engram_match_key(?6)) AND (?7 = 0 OR COALESCE(visibility,'private') = ?8) AND (?9 = 0 OR COALESCE(type,'memory') = ?10) AND (CASE ?11 WHEN 1 THEN superseded_by IS NOT NULL WHEN 2 THEN superseded_by IS NULL ELSE 1 END) ORDER BY updated_at DESC, id ASC LIMIT ?12 OFFSET ?13";

/// `Stats.getStats`, recuentos (`Stats.js:100-108`).
const PENDIENTES_ACTIVAS: &str = concat!(
    "SELECT COUNT(*) FROM memories WHERE COALESCE(type,'memory') = '",
    tipo_pendiente!(),
    "' AND superseded_by IS NULL"
);
const TOTAL: &str = concat!("SELECT COUNT(*) FROM memories WHERE ", no_pendiente!());
const TOTAL_ACTIVAS: &str = concat!(
    "SELECT COUNT(*) FROM memories WHERE superseded_by IS NULL AND ",
    no_pendiente!()
);
const TOTAL_SUPERSEDIDAS: &str = concat!(
    "SELECT COUNT(*) FROM memories WHERE superseded_by IS NOT NULL AND ",
    no_pendiente!()
);
/// `Stats.getStats`, distribuciones (`Stats.js:109-129`). El `GROUP BY` agrupa por DISPLAY a
/// propósito (no por clave normalizada): es una distribución para el ojo humano y debe enseñar el
/// corpus tal cual está escrito (la normalización de 4.10.0 aplica a los filtros, no a lo que se
/// muestra). El orden entre empates de `n` es el de SQLite, igual que en Node.
const SECTORES: &str = concat!(
    "SELECT COALESCE(sector, '(sin sector)') AS sector, COUNT(*) AS n FROM memories WHERE superseded_by IS NULL AND ",
    no_pendiente!(),
    " GROUP BY sector ORDER BY n DESC"
);
const TOPICS: &str = concat!(
    "SELECT COALESCE(topic, '(sin topic)') AS topic, COUNT(*) AS n FROM memories WHERE superseded_by IS NULL AND ",
    no_pendiente!(),
    " GROUP BY topic ORDER BY n DESC"
);
const PROYECTOS: &str = concat!(
    "SELECT COALESCE(project_scope, '(sin scope)') AS project_scope, COUNT(*) AS n FROM memories WHERE superseded_by IS NULL AND ",
    no_pendiente!(),
    " GROUP BY project_scope ORDER BY n DESC"
);
const MAS_ANTIGUA: &str = concat!(
    "SELECT MIN(created_at) FROM memories WHERE ",
    no_pendiente!()
);
const MAS_RECIENTE: &str = concat!(
    "SELECT MAX(updated_at) FROM memories WHERE ",
    no_pendiente!()
);
/// `Stats.getStats`, telemetría de uso (`Stats.js:136`).
const TELEMETRIA: &str = concat!(
    "SELECT COUNT(*) AS active, SUM(CASE WHEN recall_count > 0 THEN 1 ELSE 0 END) AS ever_recalled, SUM(CASE WHEN last_recalled_at IS NOT NULL THEN 1 ELSE 0 END) AS ever_used, AVG(recall_count) AS avg_recall_count, MAX(recall_count) AS max_recall_count, AVG(importance) AS avg_importance, AVG(volatility) AS avg_volatility FROM memories WHERE superseded_by IS NULL AND ",
    no_pendiente!()
);
/// `Stats.getStats`, cobertura del grafo de entidades (`Stats.js:155`).
const ENTIDADES: &str = "SELECT (SELECT COUNT(DISTINCT memory_id) FROM memory_entities WHERE memory_id IN (SELECT id FROM memories WHERE superseded_by IS NULL)) AS with_entities, (SELECT COUNT(*) FROM memory_entities) AS entity_links, (SELECT COUNT(DISTINCT entity) FROM memory_entities) AS distinct_entities";
/// `Stats.getOriginUsefulness` (`Stats.js:184`): activas por procedencia y cuántas tienen uso real.
const UTILIDAD_POR_ORIGEN: &str = concat!(
    "SELECT COALESCE(origin, '(sin origin)') AS origin, COUNT(*) AS n, SUM(CASE WHEN useful_sum > 0 THEN 1 ELSE 0 END) AS marked, ROUND(COALESCE(SUM(useful_sum), 0), 1) AS useful_sum FROM memories WHERE superseded_by IS NULL AND COALESCE(type,'memory') NOT IN ('",
    tipo_preferencia!(),
    "', '",
    tipo_pendiente!(),
    "', '",
    tipo_relevo!(),
    "') GROUP BY COALESCE(origin, '(sin origin)') ORDER BY n DESC, origin ASC"
);
/// `topics.topicCounts` (`topics.js:171`): dos formas, solo activas o todas. En Node es la misma
/// cadena con un fragmento condicional; aquí son dos constantes.
const TOPICS_ACTIVOS: &str = "SELECT topic, COUNT(*) AS n FROM memories WHERE topic IS NOT NULL AND topic != '' AND superseded_by IS NULL GROUP BY topic ORDER BY n DESC, topic ASC";
const TOPICS_TODOS: &str = "SELECT topic, COUNT(*) AS n FROM memories WHERE topic IS NOT NULL AND topic != '' GROUP BY topic ORDER BY n DESC, topic ASC";
/// `hive-share.shareCounts` (`hive-share.js:79`). «Compartida» es lo que pasa el gate de la
/// Colmena, con su mismo texto: el recuento que se enseña es el de lo que se puede servir.
const COMPARTIDAS: &str = concat!(
    "SELECT COUNT(*), SUM(CASE WHEN ",
    crate::almacen::recuperacion::sql_compartible!(),
    " THEN 1 ELSE 0 END) FROM memories WHERE COALESCE(type,'memory') = 'memory' AND superseded_by IS NULL"
);
/// `health.js:259`: memorias activas embebibles sin vector de trigger (el recall no las
/// encuentra). Excluye los tipos no embebibles por diseño (`SQL_EXCLUDE_NON_EMBEDDED`,
/// `embedding-helpers.js:59`): `repair` mira por la misma rendija, o el arreglo sería imposible.
const SIN_VECTOR: &str = concat!("SELECT COUNT(*) FROM memories WHERE ", sin_vector!());
/// `repair.js:49`: las mismas filas que [`SIN_VECTOR`] cuenta, con su trigger para re-embeberlas.
/// El orden por id es el natural de la tabla (el de Node, que no ordenaba).
const SIN_VECTOR_FILAS: &str = concat!(
    "SELECT id, trigger FROM memories WHERE ",
    sin_vector!(),
    " ORDER BY id"
);
/// `health.js:262`: preferencias activas CON vector (residuo que debería haber purgado la apertura).
const PREFERENCIAS_CON_VECTOR: &str = concat!(
    "SELECT COUNT(*) FROM memories WHERE superseded_by IS NULL AND type='",
    tipo_preferencia!(),
    "' AND id IN (SELECT memory_id FROM memory_vectors_trigger)"
);
/// `health.js:272-273`: aristas de los dos grafos.
const ARISTAS_PMI: &str = "SELECT COUNT(*) FROM memory_edges";
const ARISTAS_SEMANTICAS: &str = "SELECT COUNT(*) FROM memory_semantic_edges";

definir_fila! {
    /// Una fila del listado de inspección (`listMemories`), sin vector.
    FilaListado {
        id: i64 = "id",
        project_scope: Option<String> = "project_scope",
        sector: Option<String> = "sector",
        topic: Option<String> = "topic",
        trigger: String = "trigger",
        lesson: String = "lesson",
        evidence: Option<String> = "evidence",
        source_path: Option<String> = "source_path",
        created_at: i64 = "created_at",
        updated_at: i64 = "updated_at",
        visibility: Option<String> = "visibility",
        tipo: Option<String> = "type",
        superseded_by: Option<i64> = "superseded_by",
        superseded_at: Option<i64> = "superseded_at",
        supersede_reason: Option<String> = "supersede_reason",
    }
}

/// Filtros de `listMemories`. Un texto vacío equivale a no filtrar (`if (sector)` de Node).
#[derive(Debug, Clone, Default)]
pub struct FiltrosListado<'a> {
    /// Sector exacto.
    pub sector: Option<&'a str>,
    /// Topic exacto.
    pub topic: Option<&'a str>,
    /// Ámbito de proyecto exacto.
    pub project_scope: Option<&'a str>,
    /// `private` o `team` (gate de la colmena).
    pub visibility: Option<&'a str>,
    /// `memory`, `preference`...
    pub tipo: Option<&'a str>,
    /// Tope de filas; sin valor, 20 (`LIST_DEFAULT_LIMIT`, #802: el `SELECT` trae lesson y
    /// evidence completos y un default alto era el pie de bala latente).
    pub limite: Option<f64>,
    /// Filas a saltar; sin valor, 0.
    pub desplazamiento: Option<f64>,
    /// Incluye también las memorias supersedidas.
    pub incluir_supersedidas: bool,
    /// Gana sobre `incluir_supersedidas`.
    pub solo_supersedidas: bool,
}

impl<'a> FiltrosListado<'a> {
    /// Los filtros desde el objeto JSON que recibía `Stats.listMemories(filters)`, con la
    /// desestructuración de Node (`Stats.js:37`): un texto «falso» para JavaScript (ausente,
    /// `null`, `""`, `0`, `false`) no filtra (`if (sector)`); `include_superseded` y
    /// `only_superseded` cuentan por verdad de JavaScript, no por `=== true`; `limit` y `offset`
    /// ausentes toman su valor por defecto, pero un `null` NO (el valor por defecto de la
    /// desestructuración solo cubre `undefined`): se liga como `NULL` (un `NaN`, que SQLite guarda
    /// como `NULL`) y SQLite responde `datatype mismatch`, como en Node.
    ///
    /// Fuente única de esta traducción: la usan la herramienta `list_memories` y el arnés
    /// diferencial del almacén.
    ///
    /// # Errors
    /// DH-1 (tipos ajenos al esquema): [`ErrorListado::FiltroNoEsTexto`] si un filtro de texto es
    /// verdadero pero no es texto (Node lo ligaba tal cual: un booleano reventaba en
    /// `better-sqlite3`, un número casaba por su texto) y [`ErrorListado::FiltroNoEsNumero`] si
    /// `limit` u `offset` no son un número ni `null` (Node ligaba un texto numérico y lo aceptaba).
    pub fn desde_js(f: &'a Objeto) -> Result<Self, ErrorListado> {
        let texto = |campo: &'static str| match f.obtener(campo) {
            Some(Json::Texto(t)) => Ok(Some(t.as_str())),
            Some(v) if es_verdadero_js(v) => Err(ErrorListado::FiltroNoEsTexto { campo }),
            _ => Ok(None),
        };
        let numero = |campo: &'static str| match f.obtener(campo) {
            None => Ok(None),
            Some(Json::Numero(n)) => Ok(Some(*n)),
            Some(Json::Nulo) => Ok(Some(f64::NAN)),
            Some(_) => Err(ErrorListado::FiltroNoEsNumero { campo }),
        };
        let verdad = |campo: &str| f.obtener(campo).is_some_and(es_verdadero_js);
        Ok(FiltrosListado {
            sector: texto("sector")?,
            topic: texto("topic")?,
            project_scope: texto("project_scope")?,
            visibility: texto("visibility")?,
            tipo: texto("type")?,
            limite: numero("limit")?,
            desplazamiento: numero("offset")?,
            incluir_supersedidas: verdad("include_superseded"),
            solo_supersedidas: verdad("only_superseded"),
        })
    }
}

/// Pareja (¿filtra?, valor) de un filtro de texto: vacío o ausente no filtra. Compartida con la
/// recuperación (`recall` filtra por sector y proyecto igual: `if (options.sector)`).
pub(crate) fn filtro(v: Option<&str>) -> (NumeroJs, Option<&str>) {
    match v.filter(|t| !t.is_empty()) {
        Some(t) => (NumeroJs(1.0), Some(t)),
        None => (NumeroJs(0.0), None),
    }
}

/// Pareja (¿filtra?, valor) del filtro de topic: se normaliza el ARGUMENTO (el corpus ya está
/// canónico) y, si la normalización lo deja vacío, el filtro sigue activo con valor NULL y no casa
/// con nada, como `topic = normalizeTopic('-')` en Node. Compartida con la recuperación.
pub(crate) fn filtro_de_topic(topic: Option<&str>) -> (NumeroJs, Option<String>) {
    match topic.filter(|t| !t.is_empty()) {
        Some(t) => (NumeroJs(1.0), normalizar_topic(Some(t))),
        None => (NumeroJs(0.0), None),
    }
}

/// Listado plano de memorias para inspección o exportación, por `updated_at` descendente
/// (`Stats.listMemories`). El topic se normaliza (el corpus ya está canónico: se normaliza el
/// argumento) y, si la normalización lo deja vacío, el filtro sigue activo y no casa con nada,
/// como en Node.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn listar_memorias(
    l: &Lectura<'_>,
    f: &FiltrosListado<'_>,
) -> Result<Vec<FilaListado>, ErrorAlmacen> {
    let (fs, vs) = filtro(f.sector);
    let ambito = nombre_vigente(l, f.project_scope)?;
    let (fp, vp) = filtro(ambito.as_deref());
    let (fv, vv) = filtro(f.visibility);
    let (ft, vt) = filtro(f.tipo);
    let (ftopic, vtopic) = filtro_de_topic(f.topic);
    let modo = if f.solo_supersedidas {
        1.0
    } else if f.incluir_supersedidas {
        0.0
    } else {
        2.0
    };
    Ok(l.conexion().preparar(LISTAR)?.filas(
        &[
            &fs,
            &vs,
            &ftopic,
            &vtopic,
            &fp,
            &vp,
            &fv,
            &vv,
            &ft,
            &vt,
            &NumeroJs(modo),
            &NumeroJs(f.limite.unwrap_or(LIMITE_PREDETERMINADO)),
            &NumeroJs(f.desplazamiento.unwrap_or(0.0)),
        ],
        FilaListado::de_fila,
    )?)
}

/// Una fila de una distribución (`{clave, n}`): el nombre del campo de la clave cambia por
/// distribución (`sector`, `topic`, `project_scope`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reparto {
    /// Valor de la dimensión (sector, topic o proyecto).
    pub clave: String,
    /// Memorias activas con ese valor.
    pub n: i64,
}

/// Telemetría de uso de las memorias activas.
#[derive(Debug, Clone, PartialEq)]
pub struct Telemetria {
    /// Activas con `recall_count > 0`; `None` sin memorias activas (la suma SQL es NULL).
    pub ever_recalled: Option<i64>,
    /// Activas que nunca se han recordado.
    pub never_recalled: i64,
    /// Activas con `last_recalled_at`; `None` sin memorias activas (la suma SQL es NULL).
    pub ever_used_in_context: Option<i64>,
    /// Media de `recall_count`; `None` sin memorias activas.
    pub avg_recall_count: Option<f64>,
    /// Máximo de `recall_count`; `None` sin memorias activas.
    pub max_recall_count: Option<f64>,
    /// Media de importancia; `None` sin memorias activas.
    pub avg_importance: Option<f64>,
    /// Media de volatilidad; `None` sin memorias activas.
    pub avg_volatility: Option<f64>,
}

/// Cobertura del grafo de entidades.
#[derive(Debug, Clone, PartialEq)]
pub struct CoberturaEntidades {
    /// Activas con al menos una entidad.
    pub active_with_entities: i64,
    /// Activas totales.
    pub active_total: i64,
    /// Porcentaje de cobertura, `active_with_entities` sobre `active_total`.
    pub coverage_pct: f64,
    /// Aristas memoria-entidad.
    pub total_links: i64,
    /// Entidades distintas.
    pub distinct_entities: i64,
}

/// Lo que devolvía `getStats`.
#[derive(Debug, Clone, PartialEq)]
pub struct Estadisticas {
    /// Memorias totales (activas más supersedidas).
    pub total: i64,
    /// Memorias vigentes.
    pub total_active: i64,
    /// Memorias sustituidas.
    pub total_superseded: i64,
    /// Acciones pendientes activas, contadas APARTE de las memorias.
    pub pending: i64,
    /// Reparto de las activas por sector.
    pub sectors: Vec<Reparto>,
    /// Los 20 primeros, o todos con `verbose`.
    pub topics: Vec<Reparto>,
    /// Topics distintos antes de recortar a los 20 primeros.
    pub topics_total_distinct: usize,
    /// `true` si `topics` se recortó.
    pub topics_truncated: bool,
    /// Reparto de las activas por ámbito de proyecto.
    pub projects: Vec<Reparto>,
    /// Creación más antigua (ms epoch); `None` sin memorias.
    pub oldest: Option<i64>,
    /// Creación más reciente (ms epoch); `None` sin memorias.
    pub newest: Option<i64>,
    /// Uso de las memorias activas.
    pub telemetry: Telemetria,
    /// Cobertura del grafo de entidades.
    pub entities: CoberturaEntidades,
}

/// `Math.round(x * 100) / 100` de Stats (`Stats.js:144`), con NULL pasando como NULL.
fn redondear_a_2(x: Option<f64>) -> Option<f64> {
    x.map(|v| redondear_js(v * 100.0) / 100.0)
}

fn numero_o_nulo(v: Option<f64>) -> Json {
    v.map_or(Json::Nulo, Json::Numero)
}

fn entero_o_nulo(v: Option<i64>) -> Json {
    v.map_or(Json::Nulo, |n| Json::Numero(n as f64))
}

/// Una distribución como lista de `{<campo>: clave, n}`.
fn reparto_a_json(filas: &[Reparto], campo: &str) -> Json {
    Json::Lista(
        filas
            .iter()
            .map(|r| {
                let mut o = Objeto::new();
                o.insertar(campo, Json::Texto(r.clave.clone()));
                o.insertar("n", Json::Numero(r.n as f64));
                Json::Objeto(o)
            })
            .collect(),
    )
}

/// ISO de una marca temporal, o NULL si no hay (`x ? new Date(x).toISOString() : null`: el 0
/// también cuenta como ausente).
fn iso_o_nulo(ms: Option<i64>) -> Json {
    match ms.filter(|m| *m != 0) {
        Some(m) => Json::Texto(iso_desde_ms(m)),
        None => Json::Nulo,
    }
}

impl Estadisticas {
    /// La forma JSON de `getStats`.
    pub fn a_json(&self) -> Json {
        let t = &self.telemetry;
        let e = &self.entities;
        let mut o = Objeto::new();
        o.insertar("total", Json::Numero(self.total as f64));
        o.insertar("total_active", Json::Numero(self.total_active as f64));
        o.insertar(
            "total_superseded",
            Json::Numero(self.total_superseded as f64),
        );
        o.insertar("pending", Json::Numero(self.pending as f64));
        o.insertar("sectors", reparto_a_json(&self.sectors, "sector"));
        o.insertar("topics", reparto_a_json(&self.topics, "topic"));
        o.insertar(
            "topics_total_distinct",
            Json::Numero(self.topics_total_distinct as f64),
        );
        o.insertar("topics_truncated", Json::Booleano(self.topics_truncated));
        o.insertar("projects", reparto_a_json(&self.projects, "project_scope"));
        o.insertar("oldest", entero_o_nulo(self.oldest));
        o.insertar("oldest_iso", iso_o_nulo(self.oldest));
        o.insertar("newest", entero_o_nulo(self.newest));
        o.insertar("newest_iso", iso_o_nulo(self.newest));
        o.insertar(
            "telemetry",
            objeto([
                ("ever_recalled", entero_o_nulo(t.ever_recalled)),
                ("never_recalled", Json::Numero(t.never_recalled as f64)),
                (
                    "ever_used_in_context",
                    entero_o_nulo(t.ever_used_in_context),
                ),
                ("avg_recall_count", numero_o_nulo(t.avg_recall_count)),
                ("max_recall_count", numero_o_nulo(t.max_recall_count)),
                ("avg_importance", numero_o_nulo(t.avg_importance)),
                ("avg_volatility", numero_o_nulo(t.avg_volatility)),
            ]),
        );
        o.insertar(
            "entities",
            objeto([
                (
                    "active_with_entities",
                    Json::Numero(e.active_with_entities as f64),
                ),
                ("active_total", Json::Numero(e.active_total as f64)),
                ("coverage_pct", Json::Numero(e.coverage_pct)),
                ("total_links", Json::Numero(e.total_links as f64)),
                (
                    "distinct_entities",
                    Json::Numero(e.distinct_entities as f64),
                ),
            ]),
        );
        Json::Objeto(o)
    }
}

/// Un recuento (`COUNT(*)`) de una sentencia sin parámetros.
fn contar(l: &Lectura<'_>, sql: &'static str) -> Result<i64, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(sql)?
        .una(&[], |f| f.entero(0))?
        .unwrap_or(0))
}

/// Una distribución `(clave, n)`.
fn repartir(l: &Lectura<'_>, sql: &'static str) -> Result<Vec<Reparto>, ErrorAlmacen> {
    Ok(l.conexion().preparar(sql)?.filas(&[], |f| {
        Ok(Reparto {
            clave: f.texto(0)?.to_owned(),
            n: f.entero(1)?,
        })
    })?)
}

/// Estadísticas globales del corpus (`Stats.getStats`): totales, distribuciones, telemetría de
/// uso y cobertura del grafo de entidades. Con `verbose` los topics salen íntegros; por defecto
/// se capan a los 20 primeros, y `topics_total_distinct` conserva el recuento real.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla alguna de las consultas de recuento o reparto.
pub fn estadisticas(l: &Lectura<'_>, verbose: bool) -> Result<Estadisticas, ErrorAlmacen> {
    let c = l.conexion();
    let pending = contar_pendientes(l)?;
    let total = contar_memorias(l)?;
    let total_active = contar(l, TOTAL_ACTIVAS)?;
    let total_superseded = contar(l, TOTAL_SUPERSEDIDAS)?;
    let sectors = repartir(l, SECTORES)?;
    let topics_completos = repartir(l, TOPICS)?;
    let topics_total_distinct = topics_completos.len();
    let topics_truncated = !verbose && topics_total_distinct > TOPICS_MAXIMOS;
    let mut topics = topics_completos;
    if topics_truncated {
        topics.truncate(TOPICS_MAXIMOS);
    }
    let projects = repartir(l, PROYECTOS)?;
    let oldest = c
        .preparar(MAS_ANTIGUA)?
        .una(&[], |f| f.opcional(0, |f, i| f.entero(i)))?
        .flatten();
    let newest = c
        .preparar(MAS_RECIENTE)?
        .una(&[], |f| f.opcional(0, |f, i| f.entero(i)))?
        .flatten();

    let telemetria = c
        .preparar(TELEMETRIA)?
        .una(&[], |f| {
            Ok((
                f.entero(0)?,
                f.opcional(1, |f, i| f.entero(i))?,
                f.opcional(2, |f, i| f.entero(i))?,
                f.opcional(3, |f, i| f.numero(i))?,
                f.opcional(4, |f, i| f.numero(i))?,
                f.opcional(5, |f, i| f.numero(i))?,
                f.opcional(6, |f, i| f.numero(i))?,
            ))
        })?
        .unwrap_or((0, None, None, None, None, None, None));
    let (activas, recordadas, usadas, media_recall, max_recall, media_imp, media_vol) = telemetria;
    let telemetry = Telemetria {
        ever_recalled: recordadas,
        // `u.active - u.ever_recalled`: con 0 filas la SUM es NULL y JavaScript lo resta como 0.
        never_recalled: activas - recordadas.unwrap_or(0),
        ever_used_in_context: usadas,
        avg_recall_count: redondear_a_2(media_recall),
        max_recall_count: max_recall,
        avg_importance: redondear_a_2(media_imp),
        avg_volatility: redondear_a_2(media_vol),
    };

    let (con_entidades, enlaces, distintas) = c
        .preparar(ENTIDADES)?
        .una(&[], |f| Ok((f.entero(0)?, f.entero(1)?, f.entero(2)?)))?
        .unwrap_or((0, 0, 0));
    let entities = CoberturaEntidades {
        active_with_entities: con_entidades,
        active_total: total_active,
        coverage_pct: if total_active != 0 {
            redondear_a_2(Some(con_entidades as f64 / total_active as f64 * 100.0)).unwrap_or(0.0)
        } else {
            0.0
        },
        total_links: enlaces,
        distinct_entities: distintas,
    };

    Ok(Estadisticas {
        total,
        total_active,
        total_superseded,
        pending,
        sectors,
        topics,
        topics_total_distinct,
        topics_truncated,
        projects,
        oldest,
        newest,
        telemetry,
        entities,
    })
}

/// Una fila de [`utilidad_por_origen`].
#[derive(Debug, Clone, PartialEq)]
pub struct UtilidadPorOrigen {
    /// Origen de captura (`(sin origin)` si no consta).
    pub origin: String,
    /// Memorias activas de ese origen.
    pub n: i64,
    /// Cuántas tienen uso real (`useful_sum > 0`).
    pub marked: i64,
    /// Suma de `useful_sum` de las memorias de ese origen.
    pub useful_sum: f64,
}

impl UtilidadPorOrigen {
    /// La forma JSON de Node.
    pub fn a_json(&self) -> Json {
        objeto([
            ("origin", Json::Texto(self.origin.clone())),
            ("n", Json::Numero(self.n as f64)),
            ("marked", Json::Numero(self.marked as f64)),
            ("useful_sum", Json::Numero(self.useful_sum)),
        ])
    }
}

/// Tasa-útil por clase de `origin` (el juez de la investigación vicaria, #471): por procedencia,
/// cuántas activas hay y cuántas con uso real. Las preferencias, pendientes y handoffs no cuentan.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn utilidad_por_origen(l: &Lectura<'_>) -> Result<Vec<UtilidadPorOrigen>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(UTILIDAD_POR_ORIGEN)?
        .filas(&[], |f| {
            Ok(UtilidadPorOrigen {
                origin: f.texto(0)?.to_owned(),
                n: f.entero(1)?,
                marked: f.entero(2)?,
                useful_sum: f.numero(3)?,
            })
        })?)
}

/// Memorias por topic, de más a menos y por nombre en empate (`topicCounts`). Por defecto solo
/// activas, como la distribución de `stats`.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn contar_topics(
    l: &Lectura<'_>,
    incluir_supersedidas: bool,
) -> Result<Vec<Reparto>, ErrorAlmacen> {
    repartir(
        l,
        if incluir_supersedidas {
            TOPICS_TODOS
        } else {
            TOPICS_ACTIVOS
        },
    )
}

/// Los conteos de [`contar_topics`] (solo activas) con la forma que consume el detector de
/// clústeres de topics: el aviso de arranque y la orden de consola leen lo mismo.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn conteos_de_topics(
    l: &Lectura<'_>,
) -> Result<Vec<crate::vocabulario::topics::ConteoDeTopic>, ErrorAlmacen> {
    Ok(contar_topics(l, false)?
        .into_iter()
        .map(|r| crate::vocabulario::topics::ConteoDeTopic {
            topic: r.clave,
            n: r.n,
        })
        .collect())
}

/// Sparks por estado de compartición, para las métricas del panel (`shareCounts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Compartidas {
    /// Sparks activos totales.
    pub total: i64,
    /// Sparks activos compartidos con el equipo.
    pub team: i64,
    /// `total - team`: siempre cuadra aunque algún día aparezca `public`.
    pub private: i64,
}

/// Cuenta los Sparks activos de verdad (`type = 'memory'`, sin supersedidas) por compartición.
/// Lo no-`team` cuenta como no compartido (la lectura que el dueño necesita).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn conteo_de_compartidas(l: &Lectura<'_>) -> Result<Compartidas, ErrorAlmacen> {
    let (total, team) = l
        .conexion()
        .preparar(COMPARTIDAS)?
        .una(&[], |f| {
            Ok((
                f.entero(0)?,
                f.opcional(1, |f, i| f.entero(i))?.unwrap_or(0),
            ))
        })?
        .unwrap_or((0, 0));
    Ok(Compartidas {
        total,
        team,
        private: total - team,
    })
}

/// Memorias del corpus (activas y supersedidas) SIN contar pendientes ni relevos: el `total` de
/// `almacen estadisticas` y de `almacen estado`. Dueño único de esa cifra: quien la enseñe (el
/// doctor incluido) la pide aquí en vez de volver a decidir qué tipos excluir.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn contar_memorias(l: &Lectura<'_>) -> Result<i64, ErrorAlmacen> {
    contar(l, TOTAL)
}

/// Pendientes activas (`pending`): el recuento aparte de las memorias, el de `almacen estadisticas`.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn contar_pendientes(l: &Lectura<'_>) -> Result<i64, ErrorAlmacen> {
    contar(l, PENDIENTES_ACTIVAS)
}

/// Filas de `memories` de CUALQUIER tipo y estado (supersedidas, preferencias, pendientes...): el
/// `total` con el que el panel pagina su listado. No es el `total` de las estadísticas, que descuenta
/// las pendientes.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn contar_todas_las_filas(l: &Lectura<'_>) -> Result<i64, ErrorAlmacen> {
    contar_filas(l)
}

/// Memorias activas embebibles sin vector de trigger (`health`).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn memorias_sin_vector(l: &Lectura<'_>) -> Result<i64, ErrorAlmacen> {
    contar(l, SIN_VECTOR)
}

/// Las memorias que [`memorias_sin_vector`] cuenta, con el texto a embeber: su trigger o, si es un
/// pendiente con condición, el que decide [`texto_a_embeber`] (`repair`, paso 1).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn memorias_a_reembeber(l: &Lectura<'_>) -> Result<Vec<(IdMemoria, String)>, ErrorAlmacen> {
    let condiciones = condiciones(l)?;
    Ok(l.conexion().preparar(SIN_VECTOR_FILAS)?.filas(&[], |f| {
        let id = IdMemoria::leer(f, 0)?;
        let condicion = condiciones.get(&id).map(String::as_str);
        Ok((id, texto_a_embeber(f.texto(1)?, condicion).into_owned()))
    })?)
}

/// Preferencias activas con vector residual (`health`): deben quedar FUERA del espacio de vecinos.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn preferencias_con_vector(l: &Lectura<'_>) -> Result<i64, ErrorAlmacen> {
    contar(l, PREFERENCIAS_CON_VECTOR)
}

/// Aristas de los dos grafos (`health`): `(PMI, semánticas)`.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn contar_aristas(l: &Lectura<'_>) -> Result<(i64, i64), ErrorAlmacen> {
    Ok((contar(l, ARISTAS_PMI)?, contar(l, ARISTAS_SEMANTICAS)?))
}
