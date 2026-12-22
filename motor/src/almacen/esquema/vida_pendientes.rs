//! Migración 4, «vida de los pendientes»: lo que se sabe de un pendiente además de su fila (de qué
//! carpeta salió, a quién o a qué espera, cuándo se revisó, cuánto se ha repetido) y el histórico de los
//! cerrados.
//!
//! Tablas aparte y no columnas de `memories`: esa fila es de todos los tipos de memoria y estos
//! datos solo existen para los pendientes. Un pendiente sin fila en `pendientes_estado` tiene los
//! valores por defecto, así que la migración no toca ninguna fila existente. Un cerrado NO está en
//! `memories`: por eso no puede aflorar en el recall, las estadísticas, el mapa ni los listados.
//!
//! ADITIVA e idempotente, con los ayudantes de `base`. Sin `WITHOUT ROWID`: la huella de
//! [`super::huella`] recorre cada tabla por `rowid`.
//!
//! Puerta pública (para `mod.rs`): [`migracion_4`].

use super::base::asegurar;
use super::InformeMigracion;
use crate::almacen::sqlite::Conexion;
use crate::error::ErrorAlmacen;

/// Tablas que crea la migración 4 (única fuente: el arnés diferencial contra Node las aparta
/// porque Node no las tiene).
#[cfg(test)]
pub(crate) const TABLAS: [&str; 2] = ["pendientes_estado", "pendientes_cerradas"];

/// Estado de un pendiente VIVO. La cascada lo borra con su fila, sea cual sea el camino del borrado.
/// `despues_de` es el id de otro pendiente, sin clave foránea: puede estar ya cerrado.
const ESTADO: &str = "
    CREATE TABLE IF NOT EXISTS pendientes_estado (
        memory_id       INTEGER PRIMARY KEY REFERENCES memories(id) ON DELETE CASCADE,
        carpeta_origen  TEXT,
        espera          TEXT NOT NULL DEFAULT 'asistente' CHECK (espera IN ('asistente', 'usuario')),
        revisada_en     INTEGER,
        revisada_por    TEXT,
        veces_dicha     INTEGER NOT NULL DEFAULT 0,
        dicha_en        INTEGER,
        pospuesta_hasta INTEGER,
        condicion       TEXT,
        despues_de      INTEGER
    );
";

/// Histórico de cerrados. `id` es el que tuvo vivo: `memories` no reutiliza ids, así que reabrirlo
/// se lo devuelve sin chocar con nadie.
const CERRADAS: &str = "
    CREATE TABLE IF NOT EXISTS pendientes_cerradas (
        id                    INTEGER PRIMARY KEY,
        trigger               TEXT NOT NULL,
        lesson                TEXT NOT NULL,
        cue_kind              TEXT,
        due_at                INTEGER,
        project_scope         TEXT,
        sector                TEXT,
        topic                 TEXT,
        wake_origin           TEXT,
        wake_session          TEXT,
        created_at            INTEGER NOT NULL,
        updated_at            INTEGER NOT NULL,
        generated_by_model    TEXT,
        generated_by_client   TEXT,
        generated_by_version  TEXT,
        generated_by_provider TEXT,
        carpeta_origen        TEXT,
        espera                TEXT NOT NULL DEFAULT 'asistente' CHECK (espera IN ('asistente', 'usuario')),
        condicion             TEXT,
        despues_de            INTEGER,
        cierre                TEXT NOT NULL CHECK (cierre IN ('hecho', 'descartado')),
        prueba                TEXT,
        cerrada_por           TEXT,
        cerrada_en            INTEGER NOT NULL
    );
";

/// Aplica la migración 4. Corre dentro de la transacción `IMMEDIATE` que abre `preparar`.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla alguna sentencia; la transacción se deshace entera.
pub(super) fn migracion_4(c: &Conexion) -> Result<InformeMigracion, ErrorAlmacen> {
    let mut informe = InformeMigracion::default();
    asegurar(c, "pendientes_estado", ESTADO, &mut informe)?;
    asegurar(c, "pendientes_cerradas", CERRADAS, &mut informe)?;
    Ok(informe)
}
