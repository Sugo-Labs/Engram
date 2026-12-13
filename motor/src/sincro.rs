//! Cerrojos que no propagan el envenenamiento.
//!
//! Un `Mutex` se «envenena» si un hilo entra en pánico con él tomado. En un demonio que vive
//! meses (y en un servidor MCP o un cliente de hooks que no deben morir por un fallo ajeno)
//! propagar ese pánico a todos los demás hilos convertiría un fallo local en una avería total.
//! Todos los cerrojos del motor protegen estructuras cuyas operaciones son atómicas
//! (inserciones, borrados, contadores), así que tras un pánico su contenido sigue siendo
//! coherente y se sigue adelante con él. Era una función copiada en cinco módulos; vive aquí una vez.
//!
//! Puerta pública: [`bloquear`].

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Toma el cerrojo ignorando el envenenamiento (ver la cabecera del módulo).
pub fn bloquear<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}
