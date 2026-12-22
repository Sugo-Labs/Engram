//! Reglas de los pendientes que no son ni almacén ni texto: cuáles tocan en la carpeta en la que se
//! está trabajando ([`cercania`]), cuáles se dicen y en qué orden ([`eleccion`]), qué se ha dicho
//! ya en cada sesión ([`sesion`]) y qué le cuentan los hooks al demonio ([`avisos`]).
//!
//! La fila y su estado son de [`crate::almacen::pendientes`]; los textos, de
//! [`crate::formato::agenda`]; las acciones, de [`crate::herramientas::agenda`]; cuándo se habla de
//! ellos, de los eventos del demonio.
//!
//! Puerta pública: [`avisos`], [`cercania`], [`eleccion`] y [`sesion`].

pub mod avisos;
pub mod cercania;
pub mod eleccion;
pub mod sesion;

use crate::config::Config;

/// Interruptor general: con `1` no se dice, no se sugiere y no se pregunta nada de los pendientes.
/// La herramienta `pending` sigue funcionando.
const INTERRUPTOR: &str = "ENGRAM_PENDIENTES_DISABLE";

/// ¿Se habla de los pendientes por iniciativa de Engram?
pub fn activos(config: &Config) -> bool {
    !config.booleano(INTERRUPTOR, false)
}
