//! Migración 3, «capas de preferencias» (Engram 5.1.0): el esquema que sostiene el registro de
//! capas, las marcas de los hooks y, para las fases siguientes, el historial y las propuestas del
//! conjunto de preferencias.
//!
//! Es una migración NUEVA y no una edición de `base::aplicar` porque una migración publicada no se
//! edita nunca (ver [`super::Migracion`]): un fichero que ya pasó por la 1 y la 2 solo recibe lo que
//! aquí se declara. Es ADITIVA e idempotente (`CREATE ... IF NOT EXISTS` y `ADD COLUMN` solo si
//! falta), con el idioma de `base`, cuyos ayudantes reutiliza.
//!
//! Lo que el usuario pierde si se deshace: nada. Las dos columnas nuevas de `memories` quedan a
//! NULL (capa base, orden al final) y las tablas nuevas las ignora un ejecutable anterior... salvo
//! que se niegue a abrir el fichero por su `user_version` ([`crate::error::ErrorAlmacen::EsquemaFuturo`]);
//! por eso la copia previa de `mod.rs` es el camino de vuelta.
//!
//! Sin `WITHOUT ROWID` en ninguna tabla: la huella de [`super::huella`] recorre cada tabla por
//! `rowid`. De `preferencias_revisiones` y `preferencias_propuestas` solo existe aquí la tabla: sus
//! dueños (el conjunto de preferencias) llegan en fases posteriores.
//!
//! Puerta pública (para `mod.rs`): [`migracion_3`].

use super::base::{anadir_columnas, asegurar, columnas_de, Columna, InformeBase};
use super::InformeMigracion;
use crate::almacen::sqlite::Conexion;
use crate::error::ErrorAlmacen;

/// Tablas que crea la migración 3 (única fuente: el arnés diferencial contra Node las aparta
/// porque Node no las tiene).
#[cfg(test)]
pub(crate) const TABLAS: [&str; 4] = [
    "capas",
    "preferencias_revisiones",
    "preferencias_propuestas",
    "marcas_de_hook",
];

/// Registro cerrado de capas. `ficheros` es una lista JSON de patrones (`[]` = capa sin freno).
const CAPAS: &str = "
    CREATE TABLE IF NOT EXISTS capas (
        nombre         TEXT PRIMARY KEY,
        cuando         TEXT NOT NULL,
        ficheros       TEXT NOT NULL,
        creada_en      INTEGER NOT NULL,
        actualizada_en INTEGER NOT NULL
    );
";

/// Historial: una instantánea completa del conjunto por revisión.
const REVISIONES: &str = "
    CREATE TABLE IF NOT EXISTS preferencias_revisiones (
        revision    INTEGER PRIMARY KEY,
        creada_en   INTEGER NOT NULL,
        origen      TEXT NOT NULL,
        resumen     TEXT NOT NULL,
        cuentas     TEXT NOT NULL,
        instantanea TEXT NOT NULL
    );
";

/// Propuestas pendientes de confirmar. El índice ÚNICO sobre `sesion_mcp` es la regla «una
/// propuesta viva por sesión MCP», impuesta por el esquema y no por quien escriba.
const PROPUESTAS: &str = "
    CREATE TABLE IF NOT EXISTS preferencias_propuestas (
        token         TEXT PRIMARY KEY,
        sesion_mcp    TEXT NOT NULL,
        revision_base INTEGER NOT NULL,
        plan          TEXT NOT NULL,
        resumen       TEXT NOT NULL,
        creada_en     INTEGER NOT NULL
    );
    CREATE UNIQUE INDEX IF NOT EXISTS idx_preferencias_propuestas_sesion
        ON preferencias_propuestas(sesion_mcp);
";

/// Marcas que dejan los hooks por contexto (sesión + agente). Su único dueño es
/// `almacen::marcas`; el esquema no sabe qué marcas existen.
const MARCAS_DE_HOOK: &str = "
    CREATE TABLE IF NOT EXISTS marcas_de_hook (
        sesion    TEXT NOT NULL,
        agente    TEXT NOT NULL,
        marca     TEXT NOT NULL,
        valor     TEXT NOT NULL,
        creada_en INTEGER NOT NULL,
        PRIMARY KEY (sesion, agente, marca)
    );
";

/// Nombres de las columnas que añade la migración 3 a `memories` (las define la lista siguiente).
#[cfg(test)]
pub(crate) const NOMBRES_DE_COLUMNAS: [&str; 2] = ["capa", "orden"];

/// Columnas de `memories` que solo usan las preferencias. Sin índice: se leen siempre junto a
/// `type = 'preference'` (decenas de filas).
const COLUMNAS_DE_PREFERENCIAS: &[Columna] = &[
    // NULL = capa base.
    ("capa", "ALTER TABLE memories ADD COLUMN capa TEXT"),
    // NULL = al final.
    ("orden", "ALTER TABLE memories ADD COLUMN orden INTEGER"),
];

/// Aplica la migración 3. Corre dentro de la transacción `IMMEDIATE` que abre `preparar`.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla alguna sentencia; la transacción se deshace entera.
pub(super) fn migracion_3(c: &Conexion) -> Result<InformeMigracion, ErrorAlmacen> {
    let mut informe: InformeBase = InformeMigracion::default();
    let columnas = columnas_de(c, "memories")?;
    anadir_columnas(
        c,
        "memories",
        &columnas,
        COLUMNAS_DE_PREFERENCIAS,
        &mut informe,
    )?;
    asegurar(c, "capas", CAPAS, &mut informe)?;
    asegurar(c, "preferencias_revisiones", REVISIONES, &mut informe)?;
    asegurar(c, "preferencias_propuestas", PROPUESTAS, &mut informe)?;
    asegurar(c, "marcas_de_hook", MARCAS_DE_HOOK, &mut informe)?;
    Ok(informe)
}
