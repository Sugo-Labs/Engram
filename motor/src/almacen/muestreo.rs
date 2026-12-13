//! Muestra aleatoria de textos del corpus para medir los anclajes del embebedor (porte de la
//! consulta de `measureAnchors` de `src/anchors.js`).
//!
//! Dueño de la ÚNICA consulta que elige qué memorias se miden: la medición no toca SQL.
//!
//! Por qué `ORDER BY RANDOM()` y no los primeros ids: tomar los Sparks más viejos sesga la
//! muestra (con n=60 sesgado las bandas medidas se invertían) y los anclajes de los que cuelgan
//! los umbrales dejaban de representar al corpus. Es lectura pura: dos llamadas dan muestras
//! distintas a propósito.
//!
//! Puerta pública: [`muestra_de_textos`], [`TextosMuestreados`].

use super::transaccion::Lectura;
use crate::error::ErrorAlmacen;

/// Memorias ACTIVAS (no supersedidas) de cualquier tipo, en orden aleatorio y acotadas.
const MUESTRA: &str =
    "SELECT trigger, lesson FROM memories WHERE superseded_by IS NULL ORDER BY RANDOM() LIMIT ?1";

/// Trigger y lesson de una memoria muestreada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextosMuestreados {
    /// Texto del trigger (se embebe como documento).
    pub trigger: String,
    /// Texto que se embebe como consulta: la lesson, o el trigger si la lesson está vacía
    /// (el `r.lesson || r.trigger` de Node).
    pub consulta: String,
}

/// Hasta `limite` memorias activas elegidas al azar.
///
/// # Errors
/// El del almacén al leer.
pub fn muestra_de_textos(
    l: &Lectura<'_>,
    limite: usize,
) -> Result<Vec<TextosMuestreados>, ErrorAlmacen> {
    // Un límite que no cabe en i64 equivale a «sin límite» para cualquier corpus real.
    let tope = i64::try_from(limite).unwrap_or(i64::MAX);
    Ok(l.conexion().preparar(MUESTRA)?.filas(&[&tope], |f| {
        let trigger = f.texto(0)?.to_owned();
        let leccion = f.texto(1)?;
        let consulta = if leccion.is_empty() {
            trigger.clone()
        } else {
            leccion.to_owned()
        };
        Ok(TextosMuestreados { trigger, consulta })
    })?)
}
