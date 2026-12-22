//! Los eventos de hook que TOCAN la base (`hook.event` del demonio): la lógica que en Node vive en
//! `src/events/hook-runners.js` y en los manejadores de `src/events/handlers/`.
//!
//! Un evento es COMPOSICIÓN de dueños que ya existen, nunca una tubería propia: el recall del
//! canario es el de la herramienta (`crate::herramientas::recall::comun`);
//! el ADN, [`crate::adn`]; las preferencias, [`crate::formato::preferencias`] y su espejo; las
//! pendientes y el handoff, el almacén y [`crate::formato::agenda`]; el candado de avisos, el
//! cerrojo de los hooks (el mismo que usa el reloj de toques); los taps, su módulo de
//! [`crate::hooks`]; las sesiones, [`crate::almacen::sesiones`]; la cosecha,
//! [`crate::almacen::cosecha`]. Aquí solo se ORDENAN esos pasos y se pega su texto.
//!
//! Reparto por responsabilidad (ningún fichero conoce dos eventos):
//! - [`arranque`]: `SessionStartHandler` (reflejos, preferencias, avisos, handoff).
//! - [`avisos`]: los avisos de arranque (registro de `notices.js`).
//! - [`prompt`]: el hook de turno (`runUserPromptHook`).
//! - [`canario_turno`]: la telemetría de sombra del turno (lo único que embebe; se hace tras contestar).
//! - [`subagente`] (`SubagentStart`).
//! - [`modelo`] (`PostModelSwitch`).
//! - [`limite`]: `toque-limite` (el despertar por límite de uso).
//! - [`antigravity`]: cuándo sembrar el arranque de Antigravity y la evidencia de turnos de su `Stop`.
//! - [`guardas`]: el freno de escritura y la guarda de turno de las capas de preferencias.
//! - [`despacho`]: el `enum` cerrado de eventos ([`Evento`]) y su ejecución.
//! - `pendientes`: decirlos con el primer mensaje, sugerirlos tras un commit y preguntar al acabar.
//! - `traspaso`: el handoff de la sesión anterior, en el arranque o con el siguiente mensaje.
//! - `vencidas`: el toque de pendientes vencidas del turno.
//! - [`zona`]: la zona del usuario y la línea de hora.
//!
//! Frontera: nada de esto lee el reloj ni el entorno del proceso por su cuenta: llega todo en
//! [`EntornoEvento`] y [`Entrada`]. Embeber va siempre FUERA del cerrojo del almacén y un fallo de un
//! paso accesorio se anota en el registro del demonio y no cae al hook (un hook jamás rompe el
//! turno del usuario).
//!
//! Puerta pública: [`EntornoEvento`], [`Entrada`], [`Evento`] y las funciones de cada evento
//! ([`session_start`], [`user_prompt`], [`subagent_start`], [`post_model_switch`],
//! [`toque_limite`]).

pub mod antigravity;
pub mod arranque;
pub mod avisos;
pub mod canario_turno;
pub mod despacho;
mod entorno;
pub mod guardas;
pub mod limite;
pub mod modelo;
mod pendientes;
pub mod prompt;
pub mod subagente;
mod traspaso;
mod vencidas;
pub mod zona;

pub use despacho::{Evento, SalidaDeEvento};
pub use entorno::{EntornoEvento, Entrada};
pub use limite::toque_limite;
pub use modelo::post_model_switch;
pub use prompt::{session_start, user_prompt};
pub use subagente::subagent_start;

#[cfg(test)]
mod diferencial;
#[cfg(test)]
mod pruebas;
#[cfg(test)]
mod pruebas_arranque;
#[cfg(test)]
mod pruebas_traspaso;
