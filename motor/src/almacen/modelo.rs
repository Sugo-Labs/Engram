//! Tipos de FILA del almacén (especificación §3.5): la memoria y sus vistas parciales.
//!
//! Por qué una macro y no un struct escrito a mano: `SparkStore.js` repite la lista de columnas en
//! decenas de `SELECT` y `Spark.js` la repite otra vez como `SPARK_FIELDS`; basta que una se
//! desincronice para leer una columna con el dato de otra. Aquí la lista vive UNA vez
//! (`con_columnas_de_memoria!`) y de ella salen el struct, la lectura por posición, el JSON y el
//! literal SQL (`columnas_memoria!`). El orden de columnas de una base depende de su historia
//! (§1.1), por eso se lee siempre con la lista explícita y nunca con `SELECT *`.
//!
//! Tipos de celda: SQLite no impone el tipo de una columna. Los ids de memoria son [`IdMemoria`] y las
//! marcas de tiempo, enteros (`i64`); los contadores y puntuaciones, `f64` (`recall_count` guarda reales en 47 filas
//! de la copia, herencia documentada en `db.js:433-437`), igual que un `Number` de JavaScript.
//!
//! Puerta pública: [`Memoria`], [`MemoriaLigera`], [`Pendiente`], [`PendienteVencida`],
//! [`Despertar`], [`LimiteDespertar`], [`CampoFila`] y la macro `columnas_memoria!`.

use crate::almacen::id::IdMemoria;
use crate::almacen::pendientes::estado::Espera;
use crate::almacen::sqlite::Fila;
use crate::almacen::Espacio;
use crate::error::ErrorSqlite;
use crate::json::{Objeto, Valor as Json};

/// Una lista de ids como el texto JSON que lee `json_each(?N)` (especificación §3.5): una sola
/// sentencia SQL para listas de cualquier tamaño, sin construir `IN (?, ?, ...)` con `format!`.
/// Es la ÚNICA forma de pasar una lista a SQL en el almacén.
pub(crate) fn ids_json(ids: &[IdMemoria]) -> Result<String, crate::error::ErrorAlmacen> {
    crate::json::escribir(&Json::Lista(ids.iter().map(|id| id.a_json()).collect())).map_err(|e| {
        crate::error::ErrorAlmacen::regla(format!("lista de ids no serializable: {e}"))
    })
}

/// Lo mismo que [`ids_json`] para una lista de textos (claves de entidad): la misma sentencia
/// sirve para cualquier número de entidades, sin `IN (?, ?...)` armado con `format!`.
pub(crate) fn textos_json(textos: &[String]) -> Result<String, crate::error::ErrorAlmacen> {
    crate::json::escribir(&Json::Lista(
        textos.iter().map(|t| Json::Texto(t.clone())).collect(),
    ))
    .map_err(|e| crate::error::ErrorAlmacen::regla(format!("lista de textos no serializable: {e}")))
}

/// Una celda que se lee de una fila por posición y se escribe como JSON.
pub trait CampoFila: Sized {
    /// Lee la columna `i`.
    ///
    /// # Errors
    ///
    /// [`ErrorSqlite`] si la columna falta o no tiene el tipo esperado.
    fn leer(f: &Fila<'_>, i: usize) -> Result<Self, ErrorSqlite>;
    /// El valor como JSON (`null` para un `None`), como lo serializa `JSON.stringify`.
    fn a_json(&self) -> Json;
}

impl CampoFila for i64 {
    fn leer(f: &Fila<'_>, i: usize) -> Result<Self, ErrorSqlite> {
        f.entero(i)
    }
    fn a_json(&self) -> Json {
        Json::Numero(*self as f64)
    }
}

impl CampoFila for f64 {
    fn leer(f: &Fila<'_>, i: usize) -> Result<Self, ErrorSqlite> {
        f.numero(i)
    }
    fn a_json(&self) -> Json {
        Json::Numero(*self)
    }
}

impl CampoFila for String {
    fn leer(f: &Fila<'_>, i: usize) -> Result<Self, ErrorSqlite> {
        f.texto(i).map(str::to_owned)
    }
    fn a_json(&self) -> Json {
        Json::Texto(self.clone())
    }
}

impl<T: CampoFila> CampoFila for Option<T> {
    fn leer(f: &Fila<'_>, i: usize) -> Result<Self, ErrorSqlite> {
        f.opcional(i, |f, i| T::leer(f, i))
    }
    fn a_json(&self) -> Json {
        self.as_ref().map_or(Json::Nulo, CampoFila::a_json)
    }
}

/// Genera el struct de una fila, su lectura por posición (en el orden de la lista) y su JSON.
///
/// Con el prefijo `solo_lectura` se omite `a_json`: las filas de uso interno de un dominio
/// (candidatas, eslabones) solo se LEEN y el dominio escribe su propio JSON. Se omite en vez de
/// silenciar el aviso de código muerto con un `allow` global, para que un `a_json` que deje de
/// usarse en una fila con JSON vuelva a avisar.
macro_rules! definir_fila {
    (solo_lectura $($resto:tt)+) => {
        $crate::almacen::modelo::definir_fila!(@base $($resto)+);
    };
    (@base $(#[$meta:meta])* $nombre:ident { $($(#[$mc:meta])* $campo:ident : $tipo:ty = $col:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq)]
        pub struct $nombre {
            // La columna ES el contrato del campo: el doc generado evita un `///` repetido por
            // cada fila y sigue a la lista de columnas si esta cambia.
            $($(#[$mc])* #[doc = concat!("Columna `", $col, "`.")] pub $campo: $tipo,)+
        }

        impl $nombre {
            /// Lee la fila con las columnas en el orden de la definición del tipo.
            ///
            /// # Errors
            ///
            /// [`ErrorSqlite`]($crate::error::ErrorSqlite) si alguna columna falta o no tiene el
            /// tipo esperado.
            #[expect(
                unused_assignments,
                reason = "el último `i += 1` no se lee: es el patrón común del macro"
            )]
            pub fn de_fila(
                f: &$crate::almacen::sqlite::Fila<'_>,
            ) -> Result<$nombre, $crate::error::ErrorSqlite> {
                let mut i = 0usize;
                Ok($nombre {
                    $($campo: {
                        let v = <$tipo as $crate::almacen::modelo::CampoFila>::leer(f, i)?;
                        i += 1;
                        v
                    },)+
                })
            }
        }
    };
    ($(#[$meta:meta])* $nombre:ident { $($(#[$mc:meta])* $campo:ident : $tipo:ty = $col:literal),+ $(,)? }) => {
        $crate::almacen::modelo::definir_fila!(@base
            $(#[$meta])* $nombre { $($(#[$mc])* $campo : $tipo = $col),+ });

        impl $nombre {
            /// Todas las columnas como objeto JSON (los nombres son los de la columna).
            pub fn a_json(&self) -> $crate::json::Valor {
                let mut o = $crate::json::Objeto::new();
                $(o.insertar($col, $crate::almacen::modelo::CampoFila::a_json(&self.$campo));)+
                $crate::json::Valor::Objeto(o)
            }
        }
    };
}
// Los módulos de dominio (uso, sesiones, experimentos...) definen sus filas con la misma macro:
// una sola lectura por posición y un solo JSON de fila, en vez de una copia por dominio.
pub(crate) use definir_fila;

/// Nombre de cada tipo de memoria con comportamiento propio, UNA sola vez. Son macros y no solo
/// constantes porque `concat!` (con el que se componen las sentencias SQL constantes) solo acepta
/// literales; las constantes `TIPO_*` salen de ellas, así que no hay una segunda escritura.
macro_rules! tipo_preferencia {
    () => {
        "preference"
    };
}
macro_rules! tipo_relevo {
    () => {
        "handoff"
    };
}
macro_rules! tipo_pendiente {
    () => {
        "prospective"
    };
}
pub(crate) use {tipo_pendiente, tipo_preferencia, tipo_relevo};

/// Tipo de las preferencias del usuario (carril PUSH: se inyectan, no se buscan).
pub(crate) const TIPO_PREFERENCIA: &str = tipo_preferencia!();
/// Tipo del relevo de sesión (memoria de trabajo efímera).
pub(crate) const TIPO_RELEVO: &str = tipo_relevo!();
/// Tipo de las pendientes (intención diferida).
pub(crate) const TIPO_PENDIENTE: &str = tipo_pendiente!();

/// Tipos de memoria que viven fuera del espacio de similitud (`NON_EMBEDDED_TYPES` de Node,
/// `embedding-helpers.js:41`): `preference` y `handoff` son carril PUSH y no entran al KNN, ni
/// por trigger ni por lesson. Es el dueño de la regla para el espacio del TRIGGER; el del lesson
/// es [`TIPOS_SIN_LESSON`]. El SQL la recibe por [`tipos_no_embebibles_sql`], que una prueba
/// compara con este array para que no se desincronicen.
pub(crate) const TIPOS_NO_EMBEBIBLES: [&str; 2] = [TIPO_PREFERENCIA, TIPO_RELEVO];

/// Tipos que no llevan vector de lesson: los no embebibles MÁS las pendientes. Una pendiente es
/// un cue deliberado (su trigger decide cuándo vuelve a la vista) y su lesson es solo la acción a
/// cumplir, no conocimiento que se recupere por similitud; dar vector a esa lesson metía las
/// acciones en los vecinos del espacio dual y hacía que la cobertura de lesson no cuadrase nunca.
/// Dueño de la regla para el espacio del LESSON; el SQL sale de [`tipos_sin_lesson_sql`].
pub(crate) const TIPOS_SIN_LESSON: [&str; 3] = [TIPO_PREFERENCIA, TIPO_RELEVO, TIPO_PENDIENTE];

/// ÚNICA respuesta a «¿lleva esta memoria vector en este espacio?». Quien escribe, carga, cuenta,
/// repara o reindexa vectores pregunta aquí (o usa el literal SQL derivado), no decide por tipo.
/// `tipo` es el de la fila (`None` = `memory`).
pub(crate) fn lleva_vector(tipo: Option<&str>, espacio: Espacio) -> bool {
    let tipo = tipo.unwrap_or("memory");
    match espacio {
        Espacio::Trigger => !TIPOS_NO_EMBEBIBLES.contains(&tipo),
        Espacio::Lesson => !TIPOS_SIN_LESSON.contains(&tipo),
    }
}

/// La lista de [`TIPOS_NO_EMBEBIBLES`] como literal SQL (`('preference', 'handoff')`), para
/// componer sentencias constantes con `concat!`: `preparar` solo acepta `&'static str`, así que
/// no vale un `format!`.
macro_rules! tipos_no_embebibles_sql {
    () => {
        concat!(
            "('",
            $crate::almacen::modelo::tipo_preferencia!(),
            "', '",
            $crate::almacen::modelo::tipo_relevo!(),
            "')"
        )
    };
}
pub(crate) use tipos_no_embebibles_sql;

/// La lista de [`TIPOS_SIN_LESSON`] como literal SQL, para las sentencias del espacio de lesson.
macro_rules! tipos_sin_lesson_sql {
    () => {
        concat!(
            "('",
            $crate::almacen::modelo::tipo_preferencia!(),
            "', '",
            $crate::almacen::modelo::tipo_relevo!(),
            "', '",
            $crate::almacen::modelo::tipo_pendiente!(),
            "')"
        )
    };
}
pub(crate) use tipos_sin_lesson_sql;

/// La lista de las 38 columnas de `memories`, entregada a la macro que se le pase. Es la ÚNICA
/// fuente: el struct, el SQL y el JSON salen de aquí.
macro_rules! con_columnas_de_memoria {
    ($($destino:tt)+) => {
        $($destino)+! {
            id: IdMemoria = "id",
            project_scope: Option<String> = "project_scope",
            sector: Option<String> = "sector",
            topic: Option<String> = "topic",
            trigger: String = "trigger",
            lesson: String = "lesson",
            evidence: Option<String> = "evidence",
            source_path: Option<String> = "source_path",
            content_hash: String = "content_hash",
            created_at: i64 = "created_at",
            updated_at: i64 = "updated_at",
            superseded_by: Option<IdMemoria> = "superseded_by",
            superseded_at: Option<i64> = "superseded_at",
            supersede_reason: Option<String> = "supersede_reason",
            importance: Option<f64> = "importance",
            volatility: Option<f64> = "volatility",
            interaction_richness: Option<f64> = "interaction_richness",
            recall_count: Option<f64> = "recall_count",
            useful_sum: Option<f64> = "useful_sum",
            anchor: Option<String> = "anchor",
            last_recalled_at: Option<i64> = "last_recalled_at",
            last_seen_at: Option<i64> = "last_seen_at",
            last_useful_at: Option<i64> = "last_useful_at",
            origin: Option<String> = "origin",
            valid_to: Option<i64> = "valid_to",
            supersede_origin: Option<String> = "supersede_origin",
            generated_by_model: Option<String> = "generated_by_model",
            generated_by_client: Option<String> = "generated_by_client",
            generated_by_version: Option<String> = "generated_by_version",
            generated_by_provider: Option<String> = "generated_by_provider",
            tipo: Option<String> = "type",
            due_at: Option<i64> = "due_at",
            cue_kind: Option<String> = "cue_kind",
            wake_origin: Option<String> = "wake_origin",
            wake_session: Option<String> = "wake_session",
            visibility: Option<String> = "visibility",
            owner: Option<String> = "owner",
            tenant: Option<String> = "tenant",
        }
    };
}

/// Une los nombres de columna con `, ` (para `concat!`). El primero va aparte para no dejar una
/// coma colgando.
macro_rules! unir_columnas {
    ($p:ident : $tp:ty = $cp:literal $(, $c:ident : $t:ty = $col:literal)* $(,)?) => {
        concat!($cp $(, ", ", $col)*)
    };
}

/// Literal SQL con las 38 columnas de `memories`, en el orden de [`Memoria`]. Se compone con
/// `concat!` dentro de cada sentencia (la caché de sentencias solo admite `&'static str`).
macro_rules! columnas_memoria {
    () => {
        $crate::almacen::modelo::con_columnas_de_memoria!($crate::almacen::modelo::unir_columnas)
    };
}
pub(crate) use columnas_memoria;
pub(crate) use con_columnas_de_memoria;
pub(crate) use unir_columnas;

/// Macro puente: da nombre y documentación al struct de las 38 columnas.
macro_rules! definir_memoria {
    ($($resto:tt)*) => {
        definir_fila! {
            /// Fila completa de `memories` (`SELECT *` de Node, que `Spark.fromRow` recorta a 30
            /// campos: ver [`Memoria::a_json_spark`]). `tipo` es la columna `type`.
            Memoria { $($resto)* }
        }
    };
}
con_columnas_de_memoria!(definir_memoria);

/// Campos de dominio de un `Spark` (`SPARK_FIELDS` de `Spark.js`): `fromRow` copia SOLO estos y
/// descarta el resto de columnas (`supersede_origin`, `wake_*`, `visibility`, `owner`, `tenant`).
const CAMPOS_DE_SPARK: [&str; 32] = [
    "id",
    "type",
    "trigger",
    "lesson",
    "evidence",
    "content_hash",
    "due_at",
    "cue_kind",
    "topic",
    "sector",
    "project_scope",
    "source_path",
    "origin",
    "anchor",
    "importance",
    "volatility",
    "interaction_richness",
    "recall_count",
    "useful_sum",
    "created_at",
    "updated_at",
    "last_recalled_at",
    "last_seen_at",
    "last_useful_at",
    "superseded_by",
    "superseded_at",
    "supersede_reason",
    "valid_to",
    "generated_by_model",
    "generated_by_client",
    "generated_by_version",
    "generated_by_provider",
];

impl Memoria {
    /// Columnas de `Spark.fromRow` (32): lo que devuelven `getById`, `findByHash`, `listByType` y
    /// `getHandoff` de Node. Las 38 completas salen con [`Memoria::a_json`] (`listHandoffs`).
    pub fn a_json_spark(&self) -> Json {
        let Json::Objeto(todas) = self.a_json() else {
            return Json::Nulo;
        };
        let mut o = Objeto::new();
        for campo in CAMPOS_DE_SPARK {
            if let Some(v) = todas.obtener(campo) {
                o.insertar(campo, v.clone());
            }
        }
        Json::Objeto(o)
    }
}

definir_fila! {
    /// Vista ligera de una memoria (`getMemoryById`): metadatos y contenido, sin vector ni
    /// columnas de uso.
    MemoriaLigera {
        id: IdMemoria = "id",
        project_scope: Option<String> = "project_scope",
        sector: Option<String> = "sector",
        topic: Option<String> = "topic",
        trigger: String = "trigger",
        lesson: String = "lesson",
        evidence: Option<String> = "evidence",
        source_path: Option<String> = "source_path",
        content_hash: String = "content_hash",
        tipo: Option<String> = "type",
        created_at: i64 = "created_at",
        updated_at: i64 = "updated_at",
        superseded_by: Option<IdMemoria> = "superseded_by",
        superseded_at: Option<i64> = "superseded_at",
        supersede_reason: Option<String> = "supersede_reason",
    }
}

definir_fila! {
    /// Una acción pendiente activa tal como la lista `listPending`, con quién la
    /// apuntó y su estado (las columnas desde `carpeta_origen`, de `pendientes_estado`; por defecto si no tiene fila allí).
    Pendiente {
        id: IdMemoria = "id",
        trigger: String = "trigger",
        lesson: String = "lesson",
        cue_kind: Option<String> = "cue_kind",
        due_at: Option<i64> = "due_at",
        project_scope: Option<String> = "project_scope",
        created_at: i64 = "created_at",
        updated_at: i64 = "updated_at",
        wake_origin: Option<String> = "wake_origin",
        wake_session: Option<String> = "wake_session",
        generated_by_client: Option<String> = "generated_by_client",
        generated_by_model: Option<String> = "generated_by_model",
        carpeta_origen: Option<String> = "carpeta_origen",
        espera: Espera = "espera",
        revisada_en: Option<i64> = "revisada_en",
        revisada_por: Option<String> = "revisada_por",
        veces_dicha: i64 = "veces_dicha",
        dicha_en: Option<i64> = "dicha_en",
        pospuesta_hasta: Option<i64> = "pospuesta_hasta",
        condicion: Option<String> = "condicion",
        despues_de: Option<IdMemoria> = "despues_de",
        /// El pendiente vivo al que espera (`pendientes::cadena`): mientras lo esté, este no toca.
        esperando_a: Option<IdMemoria> = "esperando_a",
    }
}

/// En qué punto está un pendiente respecto a lo que lo desencadena.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Situacion {
    /// Va después de otro que sigue vivo: todavía no toca.
    EnEspera(IdMemoria),
    /// Toca cuando se cumpla su condición, que comprueba quien lo lee.
    ConCondicion,
    /// Toca ya.
    Normal,
}

impl Pendiente {
    /// En qué punto está. Esperar a otro manda sobre la condición.
    pub fn situacion(&self) -> Situacion {
        match (self.esperando_a, &self.condicion) {
            (Some(id), _) => Situacion::EnEspera(id),
            (None, Some(_)) => Situacion::ConCondicion,
            (None, None) => Situacion::Normal,
        }
    }

    /// Un pendiente sin nada especial, como los de antes de tener estado.
    #[cfg(test)]
    pub(crate) fn de_prueba(
        id: i64,
        ambito: Option<&str>,
        actualizada: i64,
        trigger: &str,
    ) -> Pendiente {
        Pendiente {
            id: crate::almacen::id::idm(id),
            trigger: trigger.to_string(),
            lesson: trigger.to_string(),
            cue_kind: Some("event".into()),
            due_at: None,
            project_scope: ambito.map(str::to_string),
            created_at: actualizada,
            updated_at: actualizada,
            wake_origin: None,
            wake_session: None,
            generated_by_client: None,
            generated_by_model: None,
            carpeta_origen: None,
            espera: Espera::Asistente,
            revisada_en: None,
            revisada_por: None,
            veces_dicha: 0,
            dicha_en: None,
            pospuesta_hasta: None,
            condicion: None,
            despues_de: None,
            esperando_a: None,
        }
    }

    /// Las claves de un pendiente que Node también tiene, en su orden.
    #[cfg(test)]
    pub(crate) const CLAVES_DE_NODE: [&'static str; 10] = [
        "id",
        "trigger",
        "lesson",
        "cue_kind",
        "due_at",
        "project_scope",
        "created_at",
        "updated_at",
        "wake_origin",
        "wake_session",
    ];

    /// [`Pendiente::a_json`] sin lo que Node no tiene: con lo que devuelve su `listPending`.
    #[cfg(test)]
    pub(crate) fn a_json_como_node(&self) -> Json {
        let mut o = Objeto::new();
        if let Json::Objeto(completo) = self.a_json() {
            for (clave, valor) in completo
                .iter()
                .filter(|(k, _)| Self::CLAVES_DE_NODE.contains(k))
            {
                o.insertar(clave, valor.clone());
            }
        }
        Json::Objeto(o)
    }

    /// ¿Ha llegado ya su hora? El instante exacto cuenta como vencido; sin hora no vence nunca.
    pub fn vencido_en(&self, ahora: i64) -> bool {
        self.due_at.is_some_and(|d| d <= ahora)
    }

    /// ¿Está pospuesta y aún no ha llegado su día?
    pub fn pospuesta_en(&self, ahora: i64) -> bool {
        self.pospuesta_hasta.is_some_and(|h| h > ahora)
    }

    /// ¿Es la señal de un límite de uso? La crea el motor para despertar una sesión: no es un
    /// encargo de nadie y no se enseña como tal.
    pub fn es_senal_de_limite(&self) -> bool {
        self.wake_origin.as_deref() == Some("limite")
    }
}

definir_fila! {
    /// Pendiente vencida o despertar vencido (`duePending` y `dueWakes`: mismas columnas).
    PendienteVencida {
        id: IdMemoria = "id",
        trigger: String = "trigger",
        lesson: String = "lesson",
        due_at: i64 = "due_at",
        project_scope: Option<String> = "project_scope",
        wake_origin: Option<String> = "wake_origin",
        wake_session: Option<String> = "wake_session",
    }
}

definir_fila! {
    /// Próxima pendiente que despierta (`nextWake`).
    Despertar {
        id: IdMemoria = "id",
        due_at: i64 = "due_at",
    }
}

definir_fila! {
    /// La fila viva de origen `limite` de una sesión (`wakeLimiteDe`).
    LimiteDespertar {
        id: IdMemoria = "id",
        trigger: String = "trigger",
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;

    #[test]
    fn la_lista_de_columnas_son_38_y_el_sql_las_une_con_comas() {
        let sql = columnas_memoria!();
        assert_eq!(sql.split(", ").count(), 38);
        assert!(sql.starts_with("id, project_scope, sector"));
        assert!(sql.ends_with("visibility, owner, tenant"));
        assert!(sql.contains(", type, "));
    }

    #[test]
    fn los_campos_de_spark_son_un_subconjunto_de_las_columnas() {
        let sql = columnas_memoria!();
        let columnas: Vec<&str> = sql.split(", ").collect();
        for c in CAMPOS_DE_SPARK {
            assert!(columnas.contains(&c), "{c} no es columna de memories");
        }
    }

    #[test]
    fn el_literal_sql_de_tipos_no_embebibles_sale_del_mismo_array() {
        let esperado = format!(
            "({})",
            TIPOS_NO_EMBEBIBLES
                .iter()
                .map(|t| format!("'{t}'"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        assert_eq!(tipos_no_embebibles_sql!(), esperado);
    }

    fn literal_sql(tipos: &[&str]) -> String {
        format!(
            "({})",
            tipos
                .iter()
                .map(|t| format!("'{t}'"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }

    #[test]
    fn el_literal_sql_de_tipos_sin_lesson_sale_del_mismo_array() {
        assert_eq!(tipos_sin_lesson_sql!(), literal_sql(&TIPOS_SIN_LESSON));
    }

    #[test]
    fn cada_tipo_lleva_los_espacios_que_le_tocan() {
        use Espacio::{Lesson, Trigger};
        for normal in [None, Some("memory")] {
            assert!(lleva_vector(normal, Trigger) && lleva_vector(normal, Lesson));
        }
        for sin_nada in [TIPO_PREFERENCIA, TIPO_RELEVO] {
            assert!(!lleva_vector(Some(sin_nada), Trigger));
            assert!(!lleva_vector(Some(sin_nada), Lesson));
        }
        assert!(lleva_vector(Some(TIPO_PENDIENTE), Trigger));
        assert!(!lleva_vector(Some(TIPO_PENDIENTE), Lesson));
    }
}
