//! Guarda de una transacción abierta con `BEGIN`: la deshace en `Drop` si nadie la confirmó.
//!
//! CAUSA RAÍZ (auditoría 09/12, M4-01): `en_instantanea`, `leer_coherente` y
//! `en_transaccion_inmediata` abrían la transacción, llamaban a la cláusula del llamador y cerraban
//! a mano DESPUÉS. Si la cláusula entraba en pánico (rust.md B.6 lo prevé, capturado en la cima del
//! hilo) no había `Drop` que hiciera el `ROLLBACK`: la conexión quedaba con `BEGIN` abierto, toda
//! escritura posterior fallaba con «cannot start a transaction within a transaction» hasta reiniciar
//! el demonio, y en las lecturas la instantánea retenida bloqueaba el punto de control del WAL.
//! Con la guarda el cierre lo hace el desenrollado, y también cualquier salida anticipada que no
//! pase por [`GuardaDeTransaccion::confirmar`]. Es el único dueño de «`BEGIN` ... `ROLLBACK` si no
//! se confirmó» para las funciones con cláusula; [`Transaccion`](crate::almacen::Transaccion) añade
//! encima los cambios de vectores pendientes y los puntos de guardado.
//!
//! Puerta pública: [`GuardaDeTransaccion`].

use super::conexion::{Conexion, TipoTransaccion};
use crate::error::ErrorSqlite;
use std::cell::Cell;

/// Transacción abierta que se deshace al soltarla salvo que se confirme.
#[must_use = "soltar la guarda deshace la transacción"]
pub struct GuardaDeTransaccion<'a> {
    conexion: &'a Conexion,
    /// Dónde anotar que un `ROLLBACK` falló y la conexión ya no es de fiar (el almacén la reabre).
    /// `None` donde no hay quien reabra (el error que importa es el de la cláusula).
    reabrir: Option<&'a Cell<bool>>,
}

impl<'a> GuardaDeTransaccion<'a> {
    /// Abre la transacción del tipo dado.
    ///
    /// # Errors
    ///
    /// El de SQLite al ejecutar el `BEGIN` (base ocupada, transacción ya abierta...); entonces no
    /// hay guarda ni nada que deshacer.
    pub fn abrir(
        conexion: &'a Conexion,
        tipo: TipoTransaccion,
        reabrir: Option<&'a Cell<bool>>,
    ) -> Result<Self, ErrorSqlite> {
        conexion.iniciar(tipo)?;
        Ok(Self::adoptar(conexion, reabrir))
    }

    /// Toma a su cargo una transacción que quien llama YA abrió con `BEGIN`. Existe para
    /// `Almacen::leer_coherente` y `Almacen::escribir`: el `BEGIN` se abre antes de que la guarda
    /// pueda crearse sobre la conexión del propio almacén, y la transacción puede pasar después a
    /// otro dueño (véase [`GuardaDeTransaccion::ceder`]).
    pub fn adoptar(conexion: &'a Conexion, reabrir: Option<&'a Cell<bool>>) -> Self {
        Self { conexion, reabrir }
    }

    /// Suelta la guarda SIN deshacer: la transacción sigue abierta y pasa a otro dueño (la
    /// `Transaccion` de `Almacen::escribir`, que lleva su propia guarda en `Drop`). Existe porque
    /// la recarga del índice necesita la guarda viva (para cubrir un pánico) y después `&mut self`
    /// para volcar el resultado, y ambas cosas no caben a la vez con el préstamo de la conexión.
    /// Quien la llama garantiza que entre la cesión y el nuevo dueño no queda nada que pueda fallar.
    pub fn ceder(self) {
        // `forget` es seguro: la guarda solo guarda referencias, no hay nada que liberar.
        std::mem::forget(self);
    }

    /// Confirma (`COMMIT`). Si falla, la guarda se suelta aquí y su `Drop` deshace lo que SQLite no
    /// haya deshecho ya por su cuenta.
    ///
    /// # Errors
    ///
    /// El de SQLite al ejecutar el `COMMIT` (disco lleno, base ocupada...).
    pub fn confirmar(self) -> Result<(), ErrorSqlite> {
        self.conexion.confirmar()
    }
}

impl Drop for GuardaDeTransaccion<'_> {
    fn drop(&mut self) {
        // Tras un `COMMIT` correcto ya no hay transacción; y si SQLite deshizo por su cuenta
        // (disco lleno...) tampoco: en ambos casos no hay nada que deshacer.
        if self.conexion.en_transaccion() && self.conexion.deshacer().is_err() {
            if let Some(r) = self.reabrir {
                r.set(true);
            }
        }
    }
}
