//! Cadena de supersesión en la salida del recall (porte de `stageSupersedeChain`,
//! `ScoringPipeline.js:418-428`): toda memoria del resultado (primario y anexos) que PARTICIPA en
//! una cadena lleva su línea temporal completa como índice de punteros. Participa si fue
//! supersedida o si supersedió a otra; las demás no llevan nada, así que con las supersedidas
//! ocultas (lo normal) la salida no cambia. Las consultas son del almacén (`ciclo`).
//!
//! Puerta pública: [`cadena_si_participa`].

use crate::almacen::ciclo::{cadena, tiene_predecesora, Cadena};
use crate::almacen::modelo::Memoria;
use crate::almacen::Lectura;
use crate::error::ErrorAlmacen;

/// La cadena de `m` si participa en una; `None` si no.
///
/// # Errors
///
/// El error del almacén al leer.
pub fn cadena_si_participa(l: &Lectura<'_>, m: &Memoria) -> Result<Option<Cadena>, ErrorAlmacen> {
    if m.superseded_by.is_some() || tiene_predecesora(l, m.id)? {
        Ok(Some(cadena(l, m.id)?))
    } else {
        Ok(None)
    }
}
