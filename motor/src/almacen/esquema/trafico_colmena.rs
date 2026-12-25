//! Migración 5, «tráfico de la Colmena»: un contador por día, suceso y compañero, para que el panel
//! pueda enseñar lo que se ha pedido y servido a lo largo del tiempo.
//!
//! Tabla aparte, sin una fila por suceso: solo sumas, así que crece con los días y no con el tráfico.
//! El compañero va como huella, nunca como dueño ni como texto de la pregunta.
//!
//! ADITIVA e idempotente, con los ayudantes de `base`. Sin `WITHOUT ROWID`: la huella de
//! [`super::huella`] recorre cada tabla por `rowid`.
//!
//! Puerta pública (para `mod.rs`): [`migracion_5`].

use super::base::asegurar;
use super::InformeMigracion;
use crate::almacen::sqlite::Conexion;
use crate::error::ErrorAlmacen;

/// Tablas que crea la migración 5 (única fuente: el arnés diferencial contra Node las aparta
/// porque Node no las tiene).
#[cfg(test)]
pub(crate) const TABLAS: [&str; 1] = ["colmena_trafico"];

/// `dia` es `YYYY-MM-DD` en la hora local del usuario; `par`, la huella del compañero o vacío.
const TRAFICO: &str = "
    CREATE TABLE IF NOT EXISTS colmena_trafico (
        dia    TEXT NOT NULL,
        cuenta TEXT NOT NULL,
        par    TEXT NOT NULL DEFAULT '',
        n      INTEGER NOT NULL,
        PRIMARY KEY (dia, cuenta, par)
    );
";

/// Aplica la migración 5. Corre dentro de la transacción `IMMEDIATE` que abre `preparar`.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la sentencia; la transacción se deshace entera.
pub(super) fn migracion_5(c: &Conexion) -> Result<InformeMigracion, ErrorAlmacen> {
    let mut informe = InformeMigracion::default();
    asegurar(c, "colmena_trafico", TRAFICO, &mut informe)?;
    Ok(informe)
}
