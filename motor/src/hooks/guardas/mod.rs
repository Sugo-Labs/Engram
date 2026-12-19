//! Guardas de escritura de las capas de preferencias (Engram 5.1.0): el freno que obliga a cargar
//! una capa antes de escribir un fichero que la delata, y la guarda que impide proponer y confirmar
//! un cambio de preferencias en el mismo turno.
//!
//! Es el dueño ÚNICO de: qué herramientas se vigilan y cómo se saca la ruta de la entrada de cada
//! una ([`herramientas`]), los nombres de las marcas y el contexto que las clava ([`contexto`]), el
//! texto del frenazo ([`texto`]), los contadores ([`contadores`]) y el interruptor
//! ([`freno_activo`]). El registro de capas y las marcas son del almacén y se les PIDE; aquí no se
//! recalcula nada suyo.
//!
//! Camino real, el de los demás hooks que necesitan la base: el proceso del hook ([`cliente`])
//! reenvía al demonio el evento recortado (`hook.event`, evento `guardas`) y el demonio
//! ([`servidor`]) lee el registro y las marcas con el almacén que ya tiene abierto. Por qué no
//! abrir la base en el proceso del hook: ver [`servidor`].
//!
//! Qué hace cada hook (spec, apartado 8):
//! - `PostToolUse` de `get_preferences(capa)`: marca la capa como cargada para el contexto.
//! - `PreToolUse` de una herramienta de escritura: deniega si la ruta delata una capa no cargada.
//! - `PreToolUse` de `set_preference`: anota el turno de una propuesta y deniega la confirmación del
//!   mismo turno.
//! - `SessionStart` con origen `compact` o `clear` borra las marcas de la sesión; `SubagentStop`,
//!   las del peón; el cierre del demonio poda las antiguas.
//!
//! Puerta pública: [`freno_activo`], [`puede_denegar`], [`fallos_internos`], [`denegaciones`],
//! [`vigiladas`], [`Fase`] y los submódulos.

pub mod cliente;
pub mod contadores;
pub mod contexto;
pub mod herramientas;
pub mod servidor;
pub mod texto;

pub use contadores::{denegaciones, fallos_internos};
pub use herramientas::{vigiladas, Fase};

use super::perfiles::es_push;
use crate::config::Config;

/// Variable que apaga el freno y la guarda de turno (no el marcado de las capas cargadas).
pub const VAR_FRENO: &str = "ENGRAM_FRENO_CAPAS";

/// ¿Están encendidos el freno y la guarda de turno? Por defecto sí: solo `0` o `false` los apagan.
pub fn freno_activo(config: &Config) -> bool {
    config.booleano(VAR_FRENO, true)
}

/// ¿Admite el cliente que un hook de `PreToolUse` deniegue la herramienta? Se lee del perfil del
/// cliente (`recursos/perfiles-cliente.json`): solo un `PreToolUse` con capacidad de actuar (`PUSH`)
/// vale; en un cliente cuyo `PreToolUse` solo decide permisos sin que Engram intervenga (`PULL`) o
/// que no lo tiene, el freno no hace nada.
pub fn puede_denegar(cliente: &str) -> bool {
    es_push(cliente, "PreToolUse")
}

#[cfg(test)]
mod pruebas;
