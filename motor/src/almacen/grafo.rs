//! SQL del grafo-lite (`Graph.js`): entidades, co-recall, aristas semánticas, PMI y sus vecinos.
//!
//! Tres clases de arista entre memorias, todas derivadas del USO y no etiquetadas por IA (salvo las
//! entidades, que el agente sí marca en `remember`): entidad compartida (`memory_entities`),
//! co-recall Hebbiano (`memory_corecall`, que alimenta el PMI de `memory_edges`) y similitud
//! semántica trigger-trigger (`memory_semantic_edges`). El PESO de las aristas lo da el uso, no la
//! etiqueta.
//!
//! Reparto por responsabilidad (un fichero cada una; aquí solo la puerta):
//! - `completo`: lectura del grafo entero (nodos y pares de cada clase) para el mapa del corpus;
//! - `entidades`: asociar entidades a una memoria y vecinos por entidad compartida;
//! - `corecall`: registrar y podar el co-recall;
//! - `semantico`: reconstruir las aristas semánticas y leer sus vecinos;
//! - `pmi`: refrescar las aristas PMI y leer los vecinos del grafo;
//! - `posiciones`: formato, validación, huella y guardado de las posiciones del mapa.
//!
//! Aquí vive el SQL, no la política: qué umbral usar, cuándo refrescar o qué hacer con el
//! resultado son del dominio (`motor::grafo`, que pedirá los datos con estas funciones y nunca
//! verá SQL). Los puentes del recall (`bridges.js`) viven en `recuperacion`, que reutiliza de aquí
//! el IDF y el display de las entidades.
//!
//! Qué cambia frente a Node: DA-4 (F-3), la reconstrucción de las aristas semánticas es atómica
//! (`semantico`); DA-1 y DA-2 en los vecinos y similitudes (ver cada módulo).
//!
//! Puerta pública: todo lo que reexportan los submódulos.

mod completo;
mod corecall;
mod entidades;
mod pmi;
mod posiciones;
mod semantico;

pub use completo::{
    leer_grafo_fuerte, leer_pares_entidad, GrafoFuerte, NodoMapa, ParEntidad, ParHermanas,
    ParJuntas, ParParecido, ParesEntidad,
};
pub use corecall::{podar_corecall, registrar_corecall};
/// Compartido con la recuperación: los puentes del recall usan el mismo IDF y display de entidad.
pub(crate) use entidades::{display_de, idf_por_frecuencia, total_de_activas};
pub use entidades::{
    poner_entidades, vecinos_por_entidad, PuntuacionVecino, ResultadoEntidades, VecinoEntidad,
};
pub use pmi::{refrescar_pmi, vecinos_del_grafo, ResumenPmi, VecinoGrafo};
pub use posiciones::{
    calcular_huella, guardar_posiciones, leer_posiciones, redondear_milesimas, MotivoDescarte,
    NodoDeHuella, ParDeHuella, Posicion, PosicionesGuardadas, CLAVE as CLAVE_DE_POSICIONES,
};
/// El SQL de los nodos de las aristas semánticas (activas con vector): lo comparten la comprobación
/// de DA-1 del arnés diferencial y los vectores del corpus que pide el blanqueo, sin copiarlo.
pub(crate) use semantico::NODOS as NODOS_DE_ARISTAS;
pub use semantico::{
    reconstruir_aristas_semanticas, vecinos_semanticos, ResumenAristas, VecinoSemantico,
};
