//! Migración 1, «esquema de Node»: porte de `migrate` de `src/db.js` (4.22) SIN las tablas
//! virtuales `vec0` y SIN la purga de sus vectores (de eso se ocupan las migraciones de
//! vectores, paso 4 del plan).
//!
//! Por qué un solo camino para base nueva y base vieja (DRY, especificación §1.3): `migrate` de
//! Node ya era idempotente (crea lo que falta, añade con `ALTER` las columnas ausentes que
//! detecta con `pragma_table_info`), así que una base nueva y una de cualquier versión pasan por
//! las mismas sentencias en el MISMO orden. El orden importa: `ALTER TABLE ADD COLUMN` añade la
//! columna al final, así que el orden de columnas de `memories` (que el motor no usa por
//! posición, pero sí `SELECT *` de huellas y volcados) sale idéntico al de Node, y `sqlite_schema`
//! también.
//!
//! Qué NO hace, a propósito: los arreglos de DATOS de `migrate` (tipo NULL, `kind` de
//! experimentos, topics, riqueza) viven en `arreglos.rs` (F-8/DA-9); el sello del perfil del
//! embebedor (`ensureEmbedderProfile`) es del paso de vectores, que conoce el perfil.
//!
//! Puerta pública: [`aplicar`] (la llama `mod.rs`, siempre dentro de una transacción) e
//! [`InformeBase`].

use super::{existe_tabla, InformeMigracion};
use crate::almacen::sqlite::Conexion;
use crate::error::ErrorAlmacen;

/// Versión de `user_version` que marca «esquema de Node 3.23+ con el volteo de visibilidad
/// hecho» (`OPEN_BY_DEFAULT_VERSION`, `db.js:630`). Por debajo, la base es anterior al volteo.
pub(super) const VERSION_VOLTEO_VISIBILIDAD: u32 = 1;

// ── Tabla base y sus índices (`db.js:323-340`) ─────────────────────────────────────────────
const MEMORIES_BASE: &str = "
    CREATE TABLE IF NOT EXISTS memories (
        id              INTEGER PRIMARY KEY AUTOINCREMENT,
        project_scope   TEXT,
        sector          TEXT,
        topic           TEXT,
        trigger         TEXT NOT NULL,
        lesson          TEXT NOT NULL,
        evidence        TEXT,
        source_path     TEXT,
        content_hash    TEXT UNIQUE NOT NULL,
        created_at      INTEGER NOT NULL,
        updated_at      INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_memories_sector        ON memories(sector);
    CREATE INDEX IF NOT EXISTS idx_memories_topic         ON memories(topic);
    CREATE INDEX IF NOT EXISTS idx_memories_project_scope ON memories(project_scope);
    CREATE INDEX IF NOT EXISTS idx_memories_content_hash  ON memories(content_hash);
";

/// Columnas de `memories` y su `ALTER`, en grupos separados por los índices que Node crea entre
/// ellos. Una columna por línea: `(nombre, sentencia)`. Causa raíz del formato de lista:
/// SQLite no admite `ADD COLUMN IF NOT EXISTS`, así que cada una se añade solo si
/// `pragma_table_info` no la ve (`db.js:383-624`).
pub(super) type Columna = (&'static str, &'static str);

/// Fase 5: ciclo de vida (supersesión).
const GRUPO_SUPERSESION: &[Columna] = &[
    (
        "superseded_by",
        "ALTER TABLE memories ADD COLUMN superseded_by INTEGER REFERENCES memories(id)",
    ),
    (
        "superseded_at",
        "ALTER TABLE memories ADD COLUMN superseded_at INTEGER",
    ),
    (
        "supersede_reason",
        "ALTER TABLE memories ADD COLUMN supersede_reason TEXT",
    ),
];
const INDICE_SUPERSEDED_BY: &str =
    "CREATE INDEX IF NOT EXISTS idx_memories_superseded_by ON memories(superseded_by)";

/// Fases 8 y siguientes: peso temporal, utilidad, anclas, origen, provenance. Sin índices
/// entre ellas, salvo los tres de `generated_by_*` al final.
const GRUPO_PESOS_Y_PROVENANCE: &[Columna] = &[
    (
        "importance",
        "ALTER TABLE memories ADD COLUMN importance REAL NOT NULL DEFAULT 0.5",
    ),
    (
        "volatility",
        "ALTER TABLE memories ADD COLUMN volatility REAL NOT NULL DEFAULT 0.3",
    ),
    // El DEFAULT 0,5 coincide con la fórmula de riqueza para un Spark sin marcas (0/0).
    (
        "interaction_richness",
        "ALTER TABLE memories ADD COLUMN interaction_richness REAL NOT NULL DEFAULT 0.5",
    ),
    (
        "recall_count",
        "ALTER TABLE memories ADD COLUMN recall_count INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "useful_sum",
        "ALTER TABLE memories ADD COLUMN useful_sum REAL NOT NULL DEFAULT 0",
    ),
    ("anchor", "ALTER TABLE memories ADD COLUMN anchor TEXT"),
    (
        "last_recalled_at",
        "ALTER TABLE memories ADD COLUMN last_recalled_at INTEGER",
    ),
    (
        "last_seen_at",
        "ALTER TABLE memories ADD COLUMN last_seen_at INTEGER",
    ),
    (
        "last_useful_at",
        "ALTER TABLE memories ADD COLUMN last_useful_at INTEGER",
    ),
    ("origin", "ALTER TABLE memories ADD COLUMN origin TEXT"),
    (
        "valid_to",
        "ALTER TABLE memories ADD COLUMN valid_to INTEGER",
    ),
    (
        "supersede_origin",
        "ALTER TABLE memories ADD COLUMN supersede_origin TEXT",
    ),
    (
        "generated_by_model",
        "ALTER TABLE memories ADD COLUMN generated_by_model TEXT",
    ),
    (
        "generated_by_client",
        "ALTER TABLE memories ADD COLUMN generated_by_client TEXT",
    ),
    (
        "generated_by_version",
        "ALTER TABLE memories ADD COLUMN generated_by_version TEXT",
    ),
    (
        "generated_by_provider",
        "ALTER TABLE memories ADD COLUMN generated_by_provider TEXT",
    ),
];
const INDICES_GENERATED_BY: &str = "
    CREATE INDEX IF NOT EXISTS idx_memories_generated_by_model    ON memories(generated_by_model);
    CREATE INDEX IF NOT EXISTS idx_memories_generated_by_client   ON memories(generated_by_client);
    CREATE INDEX IF NOT EXISTS idx_memories_generated_by_provider ON memories(generated_by_provider);
";

/// `type` (preferencias, handoffs...). Las filas previas quedan NULL: su normalización a
/// `'memory'` es un arreglo de datos (`arreglos.rs`).
const COLUMNA_TYPE: Columna = ("type", "ALTER TABLE memories ADD COLUMN type TEXT");
const INDICE_TYPE: &str = "CREATE INDEX IF NOT EXISTS idx_memories_type ON memories(type)";

/// Memoria prospectiva (`due_at`, `cue_kind`) y su índice PARCIAL (solo filas con plazo).
const GRUPO_PROSPECTIVA: &[Columna] = &[
    ("due_at", "ALTER TABLE memories ADD COLUMN due_at INTEGER"),
    ("cue_kind", "ALTER TABLE memories ADD COLUMN cue_kind TEXT"),
];
const INDICE_DUE: &str =
    "CREATE INDEX IF NOT EXISTS idx_memories_due ON memories(due_at) WHERE due_at IS NOT NULL";

/// Toque en el hombro (`wake_*`): sin índice propio.
const GRUPO_DESPERTAR: &[Columna] = &[
    (
        "wake_origin",
        "ALTER TABLE memories ADD COLUMN wake_origin TEXT",
    ),
    (
        "wake_session",
        "ALTER TABLE memories ADD COLUMN wake_session TEXT",
    ),
];

/// Colmena (`db.js:614-624`). `visibility` nace «open-by-default» (`'team'`) en bases que no
/// la tenían; las que ya la tenían conservan su `DEFAULT` histórico (`'private'`): por eso el
/// motor escribe siempre el valor explícito y nunca confía en el `DEFAULT` (especificación §1.1).
const GRUPO_COLMENA: &[Columna] = &[
    (
        "visibility",
        "ALTER TABLE memories ADD COLUMN visibility TEXT NOT NULL DEFAULT 'team'",
    ),
    ("owner", "ALTER TABLE memories ADD COLUMN owner TEXT"),
    ("tenant", "ALTER TABLE memories ADD COLUMN tenant TEXT"),
];

/// Volteo UNICO del corpus previo a «open-by-default» (`db.js:625-634`): solo si `user_version`
/// era 0, para no repisar las ocultaciones (`'private'`) que el dueño haga después. Solo Sparks
/// reales (`type` memoria o NULL). Cada fila tocada dispara el disparador de FTS, como en Node.
const VOLTEO_VISIBILIDAD: &str = "UPDATE memories SET visibility = 'team' WHERE COALESCE(visibility,'private') <> 'team' AND COALESCE(type,'memory') = 'memory'";

/// `DROP INDEX` del índice simple que creó 3.13.0 y su sustituto compuesto (la forma del gate
/// federado: `visibility` + `tenant`).
const INDICES_COLMENA: &str = "
    DROP INDEX IF EXISTS idx_memories_visibility;
    CREATE INDEX IF NOT EXISTS idx_memories_visibility_tenant ON memories(visibility, tenant);
";

// ── FTS5 de contenido externo y sus tres disparadores (`db.js:646-669`) ────────────────────
const FTS: &str = "
    CREATE VIRTUAL TABLE memories_fts USING fts5(
        trigger, lesson,
        content='memories', content_rowid='id',
        tokenize='unicode61 remove_diacritics 2'
    );
    CREATE TRIGGER memories_fts_ai AFTER INSERT ON memories BEGIN
        INSERT INTO memories_fts(rowid, trigger, lesson) VALUES (new.id, new.trigger, new.lesson);
    END;
    CREATE TRIGGER memories_fts_ad AFTER DELETE ON memories BEGIN
        INSERT INTO memories_fts(memories_fts, rowid, trigger, lesson) VALUES('delete', old.id, old.trigger, old.lesson);
    END;
    CREATE TRIGGER memories_fts_au AFTER UPDATE ON memories BEGIN
        INSERT INTO memories_fts(memories_fts, rowid, trigger, lesson) VALUES('delete', old.id, old.trigger, old.lesson);
        INSERT INTO memories_fts(rowid, trigger, lesson) VALUES (new.id, new.trigger, new.lesson);
    END;
";
/// Pobla el índice desde las memorias ya existentes (solo al crearlo).
const FTS_RECONSTRUIR: &str = "INSERT INTO memories_fts(memories_fts) VALUES('rebuild')";

// ── Tablas hijas y de apoyo, cada una con su guarda de existencia como en Node ─────────────
const ENTIDADES: &str = "
    CREATE TABLE memory_entities (
        memory_id      INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
        entity         TEXT NOT NULL,
        entity_display TEXT,
        PRIMARY KEY (memory_id, entity)
    );
    CREATE INDEX idx_memory_entities_entity ON memory_entities(entity);
    CREATE INDEX idx_memory_entities_memory ON memory_entities(memory_id);
";
const ARISTAS_PMI: &str = "
    CREATE TABLE memory_edges (
        memory_id_a       INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
        memory_id_b       INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
        entity            TEXT NOT NULL,
        pmi_score         REAL,
        cooccurrence_count INTEGER NOT NULL DEFAULT 1,
        last_computed     INTEGER NOT NULL,
        PRIMARY KEY (memory_id_a, memory_id_b, entity),
        CHECK (memory_id_a < memory_id_b)
    );
    CREATE INDEX idx_memory_edges_a ON memory_edges(memory_id_a);
    CREATE INDEX idx_memory_edges_b ON memory_edges(memory_id_b);
    CREATE INDEX idx_memory_edges_entity ON memory_edges(entity);
    CREATE INDEX idx_memory_edges_pmi ON memory_edges(pmi_score DESC);
";
const CORECALL: &str = "
    CREATE TABLE memory_corecall (
        memory_id_a        INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
        memory_id_b        INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
        cooccurrence_count INTEGER NOT NULL DEFAULT 0,
        last_seen_at       INTEGER NOT NULL,
        PRIMARY KEY (memory_id_a, memory_id_b),
        CHECK (memory_id_a < memory_id_b)
    );
    CREATE INDEX idx_memory_corecall_a ON memory_corecall(memory_id_a);
    CREATE INDEX idx_memory_corecall_b ON memory_corecall(memory_id_b);
";
const CORPUS_META: &str = "
    CREATE TABLE corpus_meta (
        key   TEXT PRIMARY KEY,
        value TEXT
    );
";
const ARISTAS_SEMANTICAS: &str = "
    CREATE TABLE memory_semantic_edges (
        memory_id_a   INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
        memory_id_b   INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
        similarity    REAL NOT NULL,
        last_computed INTEGER NOT NULL,
        PRIMARY KEY (memory_id_a, memory_id_b),
        CHECK (memory_id_a < memory_id_b)
    );
    CREATE INDEX idx_sem_edges_a ON memory_semantic_edges(memory_id_a);
    CREATE INDEX idx_sem_edges_b ON memory_semantic_edges(memory_id_b);
";
const ARISTAS_HERMANAS: &str = "
    CREATE TABLE memory_sibling_edges (
        memory_id_a INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
        memory_id_b INTEGER NOT NULL REFERENCES memories(id) ON DELETE CASCADE,
        similarity  REAL,
        origin      TEXT NOT NULL DEFAULT 'remember_related',
        created_at  INTEGER NOT NULL,
        PRIMARY KEY (memory_id_a, memory_id_b),
        CHECK (memory_id_a < memory_id_b)
    );
    CREATE INDEX idx_sibling_edges_a ON memory_sibling_edges(memory_id_a);
    CREATE INDEX idx_sibling_edges_b ON memory_sibling_edges(memory_id_b);
";

// ── Experimentos, sesiones y entregas de la colmena (`db.js:840-940`) ──────────────────────
const EXPERIMENTOS: &str = "
    CREATE TABLE IF NOT EXISTS experiments (
        id          INTEGER PRIMARY KEY,
        name        TEXT NOT NULL UNIQUE,
        kind        TEXT NOT NULL DEFAULT 'ab' CHECK (kind IN ('aa','ab')),
        arm_a       TEXT NOT NULL,
        arm_b       TEXT NOT NULL,
        status      TEXT NOT NULL DEFAULT 'running' CHECK (status IN ('running','promote_a','promote_b','no_separa','judge_broken','aa_ok','aborted')),
        wins_a      INTEGER NOT NULL DEFAULT 0,
        wins_b      INTEGER NOT NULL DEFAULT 0,
        p_b         REAL,
        p_min       REAL NOT NULL DEFAULT 0.95,
        n_min       INTEGER NOT NULL DEFAULT 100,
        n_max       INTEGER NOT NULL DEFAULT 1000,
        created_at  INTEGER NOT NULL,
        decided_at  INTEGER
    )
";
/// `kind` en bases creadas antes de que entrara en el `CREATE TABLE`. SIN el `CHECK`: SQLite no
/// sabe añadir restricciones a una tabla existente y reconstruirla por un `CHECK` no compensa
/// (el dominio valida el par de valores al crear).
const COLUMNA_KIND: Columna = (
    "kind",
    "ALTER TABLE experiments ADD COLUMN kind TEXT NOT NULL DEFAULT 'ab'",
);
const SESIONES: &str = "
    CREATE TABLE IF NOT EXISTS sessions (
        id              INTEGER PRIMARY KEY AUTOINCREMENT,
        session_key     TEXT UNIQUE NOT NULL,
        client_id       TEXT NOT NULL,
        ide_session_id  TEXT NOT NULL,
        model           TEXT,
        provider        TEXT,
        state           TEXT NOT NULL DEFAULT 'new',
        boot_source     TEXT,
        turn_count      INTEGER NOT NULL DEFAULT 0,
        boot_at         INTEGER,
        first_msg_at    INTEGER,
        ref_day         TEXT,
        last_eval_at    INTEGER,
        last_seen_at    INTEGER NOT NULL,
        created_at      INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_sessions_client    ON sessions(client_id);
    CREATE INDEX IF NOT EXISTS idx_sessions_last_seen ON sessions(last_seen_at);
    CREATE INDEX IF NOT EXISTS idx_sessions_model     ON sessions(model);
";
/// Superficie del cliente dentro de un mismo backend (nullable: los clientes de superficie única no la informan).
const COLUMNA_CLIENT_SURFACE: Columna = (
    "client_surface",
    "ALTER TABLE sessions ADD COLUMN client_surface TEXT",
);
/// Sin clave ajena a propósito: la traza debe sobrevivir a que el Spark se borre o supersida.
const HIVE_SERVES: &str = "
    CREATE TABLE IF NOT EXISTS hive_serves (
        id         INTEGER PRIMARY KEY,
        spark_id   INTEGER NOT NULL,
        ask_id     TEXT,
        to_owner   TEXT,
        to_peer    TEXT,
        served_at  INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS idx_hive_serves_spark ON hive_serves(spark_id);
";

const COLUMNAS_DE: &str = "SELECT name FROM pragma_table_info(?1)";

/// Lo que ha hecho [`aplicar`] (para el informe de la migración y para saber si fue un no-op).
pub type InformeBase = InformeMigracion;

/// Aplica el esquema de Node sobre `c`, que DEBE estar dentro de una transacción `IMMEDIATE`
/// (la abre `mod.rs`): así un corte deja el fichero como estaba y dos procesos no se pisan.
///
/// `version_inicial` es el `user_version` ANTES de empezar: el volteo de visibilidad solo corre
/// si era anterior a [`VERSION_VOLTEO_VISIBILIDAD`] (`db.js:631`), igual que en Node. Idempotente:
/// sobre un esquema completo no cambia nada.
pub(super) fn aplicar(c: &Conexion, version_inicial: u32) -> Result<InformeBase, ErrorAlmacen> {
    let mut informe = InformeBase::default();

    c.ejecutar(MEMORIES_BASE)?;
    // Node lee las columnas UNA vez, tras crear la base y antes de los `ALTER`; los nombres de
    // los grupos no se repiten, así que una lectura vale para todos (y ahorra consultas).
    let columnas = columnas_de(c, "memories")?;
    anadir_columnas(c, "memories", &columnas, GRUPO_SUPERSESION, &mut informe)?;
    c.ejecutar(INDICE_SUPERSEDED_BY)?;
    anadir_columnas(
        c,
        "memories",
        &columnas,
        GRUPO_PESOS_Y_PROVENANCE,
        &mut informe,
    )?;
    c.ejecutar(INDICES_GENERATED_BY)?;
    anadir_columnas(c, "memories", &columnas, &[COLUMNA_TYPE], &mut informe)?;
    c.ejecutar(INDICE_TYPE)?;
    anadir_columnas(c, "memories", &columnas, GRUPO_PROSPECTIVA, &mut informe)?;
    c.ejecutar(INDICE_DUE)?;
    anadir_columnas(c, "memories", &columnas, GRUPO_DESPERTAR, &mut informe)?;
    anadir_columnas(c, "memories", &columnas, GRUPO_COLMENA, &mut informe)?;
    if version_inicial < VERSION_VOLTEO_VISIBILIDAD {
        c.ejecutar(VOLTEO_VISIBILIDAD)?;
        informe.filas_tocadas += c.cambios();
    }
    c.ejecutar(INDICES_COLMENA)?;

    if !existe_tabla(c, "memories_fts")? {
        c.ejecutar(FTS)?;
        c.ejecutar(FTS_RECONSTRUIR)?;
        informe.tablas_creadas.push("memories_fts");
    }
    crear_si_falta(c, "memory_entities", ENTIDADES, &mut informe)?;
    crear_si_falta(c, "memory_edges", ARISTAS_PMI, &mut informe)?;
    crear_si_falta(c, "memory_corecall", CORECALL, &mut informe)?;
    crear_si_falta(c, "corpus_meta", CORPUS_META, &mut informe)?;
    crear_si_falta(c, "memory_semantic_edges", ARISTAS_SEMANTICAS, &mut informe)?;
    crear_si_falta(c, "memory_sibling_edges", ARISTAS_HERMANAS, &mut informe)?;

    asegurar(c, "experiments", EXPERIMENTOS, &mut informe)?;
    let columnas_experimentos = columnas_de(c, "experiments")?;
    anadir_columnas(
        c,
        "experiments",
        &columnas_experimentos,
        &[COLUMNA_KIND],
        &mut informe,
    )?;
    asegurar(c, "sessions", SESIONES, &mut informe)?;
    let columnas_sesiones = columnas_de(c, "sessions")?;
    anadir_columnas(
        c,
        "sessions",
        &columnas_sesiones,
        &[COLUMNA_CLIENT_SURFACE],
        &mut informe,
    )?;
    asegurar(c, "hive_serves", HIVE_SERVES, &mut informe)?;
    Ok(informe)
}

/// Nombres de columna de una tabla (`pragma_table_info` admite parámetro, a diferencia de
/// `PRAGMA table_info(x)`).
pub(super) fn columnas_de(c: &Conexion, tabla: &'static str) -> Result<Vec<String>, ErrorAlmacen> {
    Ok(c.preparar(COLUMNAS_DE)?
        .filas(&[&tabla], |f| f.texto(0).map(str::to_owned))?)
}

/// `ALTER TABLE ... ADD COLUMN` de cada columna del grupo que `existentes` no tenga, en orden.
pub(super) fn anadir_columnas(
    c: &Conexion,
    tabla: &'static str,
    existentes: &[String],
    grupo: &[Columna],
    informe: &mut InformeBase,
) -> Result<(), ErrorAlmacen> {
    for (nombre, alter) in grupo {
        if existentes.iter().any(|e| e == nombre) {
            continue;
        }
        c.ejecutar(alter)?;
        informe.columnas_anadidas.push(format!("{tabla}.{nombre}"));
    }
    Ok(())
}

/// Ejecuta el guion de una tabla solo si la tabla no existe (las que Node protege con una
/// consulta a `sqlite_master` porque su guion no lleva `IF NOT EXISTS`).
fn crear_si_falta(
    c: &Conexion,
    tabla: &'static str,
    guion: &'static str,
    informe: &mut InformeBase,
) -> Result<(), ErrorAlmacen> {
    if existe_tabla(c, tabla)? {
        return Ok(());
    }
    c.ejecutar(guion)?;
    informe.tablas_creadas.push(tabla);
    Ok(())
}

/// Ejecuta SIEMPRE un guion con `IF NOT EXISTS` (tabla e índices), como Node: así un índice
/// borrado de una tabla que sí existe se recrea. Anota la tabla en el informe solo si no estaba.
pub(super) fn asegurar(
    c: &Conexion,
    tabla: &'static str,
    guion: &'static str,
    informe: &mut InformeBase,
) -> Result<(), ErrorAlmacen> {
    let existia = existe_tabla(c, tabla)?;
    c.ejecutar(guion)?;
    if !existia {
        informe.tablas_creadas.push(tabla);
    }
    Ok(())
}
