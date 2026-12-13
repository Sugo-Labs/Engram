//! Propiedad 1, SUPERSEDE: verdad terreno ESTRUCTURAL (la fijó una persona al hacer `supersede`,
//! no el modelo que escribió el corpus, así que no es circular).
//!
//! Invariante con sentido de producción (el recall normal oculta las supersedidas): (a) la
//! obsoleta no aparece y (b) su refinamiento vigente es ALCANZABLE en el top-10 desde la situación
//! de la vieja, de modo que superseder no «pierde» la lección. La cabeza vigente de una cadena
//! A→B→C es C, no B (que también está supersedida y oculta), y se resuelve con
//! [`cabeza_activa`]. Una cabeza con más de una hija directa consolida varias cadenas (fusión
//! N a 1) y NO puede ser top-10 desde todas las situaciones que absorbió: exigírselo sería una
//! falsa invariante, así que se cuenta aparte, fuera del veredicto. Un filtro roto (la obsoleta
//! visible) sí cuenta siempre: es un bug real.
//!
//! Puerta pública: [`comprobar`].

use super::informe::Veredicto;
use super::sesion::{posicion, Sesion};
use crate::almacen::ciclo::cabeza_activa;
use crate::almacen::recuperacion::{hijas_directas, supersedidas};

/// Ventana en la que la versión vigente debe aparecer.
const VENTANA: usize = 10;

/// Comprueba la propiedad sobre todas las memorias supersedidas.
///
/// # Errors
/// El mensaje del fallo del almacén, del embebedor o del recall.
pub fn comprobar(s: &mut Sesion<'_>) -> Result<Veredicto, String> {
    let viejas = s
        .almacen
        .leer(supersedidas)
        .map_err(|e| e.mensaje_cliente())?;
    let (mut cumplen, mut total, mut colapsos) = (0, 0, 0);
    let mut notas = Vec::new();
    for (id, trigger) in viejas {
        let cabeza = s
            .almacen
            .leer(|l| cabeza_activa(l, id))
            .map_err(|e| e.mensaje_cliente())?
            .id;
        let filas = s.recuperar_top(&trigger, VENTANA)?;
        if posicion(&filas, id.valor()).is_some() {
            total += 1;
            notas.push(format!(
                "#{}: ¡la obsoleta APARECE en modo normal (filtro roto)!",
                id.valor()
            ));
            continue;
        }
        let hijas = s
            .almacen
            .leer(|l| hijas_directas(l, cabeza))
            .map_err(|e| e.mensaje_cliente())?;
        if hijas > 1 {
            colapsos += 1;
            continue;
        }
        total += 1;
        if posicion(&filas, cabeza.valor()).is_some_and(|p| p < VENTANA) {
            cumplen += 1;
        } else {
            notas.push(format!(
                "#{}→…→#{} (cabeza): versión vigente NO alcanzable en top-10 → drift real del trigger",
                id.valor(),
                cabeza.valor()
            ));
        }
    }
    if colapsos > 0 {
        notas.push(format!(
            "({colapsos} colapsos N→1 fuera del pass/fail: cabeza consolidada no puede ser top-10 de todas las situaciones que absorbió — falsa invariante, #639)"
        ));
    }
    Ok(Veredicto {
        nombre: "1. SUPERSEDE · refinamiento 1→1: obsoleta oculta + versión vigente alcanzable",
        cumplen,
        total,
        notas,
    })
}
