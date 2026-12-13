//! Marcador por proceso de GPU averiada (G-7). Tras un error pegajoso del controlador (acceso
//! ilegal, lanzamiento fallido...), CUDA no es fiable en este proceso hasta reiniciarlo: quien lo
//! detecta lo marca aquí y la elección (`dispositivo::elegir_con` y `Eleccion::vigente`) manda al
//! procesador desde entonces, con este motivo en el estado.
//!
//! Por qué un estado global y no del reranker: la avería es del proceso, no de un modelo. Un
//! reranker que se libera y se vuelve a cargar no debe volver a abrir la gráfica.
//!
//! Puerta pública: [`marcar_averiada`] y [`averiada`].

use std::sync::{Mutex, PoisonError};

static AVERIA: Mutex<Option<String>> = Mutex::new(None);

/// Marca la GPU como averiada en este proceso con su motivo. Se conserva el PRIMERO: los fallos
/// posteriores suelen ser consecuencia del primero y lo taparían.
pub fn marcar_averiada(motivo: &str) {
    // Un candado envenenado no deja estado a medias: guarda un `Option<String>` que se escribe
    // de una vez.
    let mut hueco = AVERIA.lock().unwrap_or_else(PoisonError::into_inner);
    if hueco.is_none() {
        *hueco = Some(motivo.to_string());
    }
}

/// El motivo de la avería, si la GPU está averiada en este proceso.
pub fn averiada() -> Option<String> {
    AVERIA
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Solo pruebas: devuelve el proceso al estado sano, para que una prueba que fuerza la avería no
/// deje sin GPU a las siguientes. Quien la llame debe tener el turno de las pruebas con GPU.
#[cfg(test)]
pub(crate) fn rearmar() {
    *AVERIA.lock().unwrap_or_else(PoisonError::into_inner) = None;
}
