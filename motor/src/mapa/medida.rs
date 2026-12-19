//! Tiempos por tramo de las peticiones del mapa, para la herramienta de medida interna
//! (`examples/mapa_de_un_fichero.rs`).
//!
//! Vive aparte para que la puerta siga siendo orquestación: es solo un registro de duraciones que
//! la puerta rellena con `Instant` (decenas de nanosegundos por tramo, despreciable frente a los
//! milisegundos que mide) y que `obtener_mapa` y `pares_entidad` descartan. No es API de producto.

use std::time::{Duration, Instant};

/// Duración de cada tramo de una petición. Los tramos que la petición no recorre quedan a cero.
#[derive(Debug, Clone, Copy, Default)]
pub struct Tramos {
    /// Lectura bajo el cerrojo: nodos, pares y posiciones guardadas con su validación.
    pub lectura: Duration,
    /// Preparación completa (suma de los cuatro siguientes más el reparto de nodos).
    pub preparacion: Duration,
    /// Preparación: agrupar los proyectos.
    pub agrupar: Duration,
    /// Preparación: pesos crudos y fusión en un par por pareja.
    pub pesos: Duration,
    /// Preparación: acotado del grafo (invariantes y recorte).
    pub acotado: Duration,
    /// Preparación: huella.
    pub huella: Duration,
    /// Decidir qué hacer con lo guardado.
    pub decision: Duration,
    /// Colocar y guardar (cero si se reutiliza lo guardado).
    pub colocacion: Duration,
    /// Encender proyectos (lee directorios si hay carpetas).
    pub encendido: Duration,
    /// Componer el valor de la respuesta.
    pub respuesta: Duration,
}

/// Cronómetro de un tramo: `let t = Cronometro::nuevo(); ...; t.fin()`.
pub(super) struct Cronometro(Instant);

impl Cronometro {
    /// Arranca.
    pub(super) fn nuevo() -> Self {
        Self(Instant::now())
    }

    /// Lo transcurrido desde que arrancó.
    pub(super) fn fin(&self) -> Duration {
        self.0.elapsed()
    }
}
