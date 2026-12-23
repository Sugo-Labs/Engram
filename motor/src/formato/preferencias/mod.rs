//! Render Markdown de las preferencias del usuario (porte de
//! `src/formatters/PreferencesFormatter.js`, ampliado con las capas de la 5.1.0).
//!
//! DUEÑO ÚNICO de todo el markdown de preferencias: lo comparten la herramienta MCP
//! `get_preferences` (PULL), el espejo de fichero que importa el cliente (PUSH), el carril en línea
//! del arranque, el arranque de subagentes y `engram coste`. Si el render viviera duplicado en
//! alguno, un cambio de formato haría divergir lo que el agente ve por cada canal. Quien lo
//! necesita pide el render; nadie compone ese texto por su cuenta.
//!
//! No lee la base ni decide el orden: recibe un [`Conjunto`] ya leído por su dueño
//! ([`crate::almacen::preferencias::leer_conjunto`]), cuyo orden canónico respeta. Así dos renders
//! seguidos sin cambios en el conjunto son idénticos byte a byte (no hay fechas ni «la última
//! tocada sube» en lo que se enseña).
//!
//! Reparto:
//! - aquí: una capa ([`render_capa`]) y «base más índice» ([`render_base_e_indice`]), que es lo
//!   que cargan el arranque, el espejo, el carril en línea, los subagentes y `get_preferences()`;
//! - [`indice`]: el bloque «Capas bajo demanda»;
//! - [`partes`]: el reparto de una lectura que no cabe en una sola respuesta;
//! - [`antes_y_despues`]: lo que se enseña al usuario antes de confirmar un plan;
//! - [`frases`]: el corte en frases y su comparación.
//!
//! Puerta pública: [`render_capa`], [`render_base_e_indice`], [`render_indice_de_capas`],
//! [`render_antes_y_despues`] y [`render_lectura`] con su [`Lectura`].

mod antes_y_despues;
mod frases;
mod indice;
mod partes;

pub use antes_y_despues::render_antes_y_despues;
pub use indice::render_indice_de_capas;
pub use partes::{render_lectura, Lectura};

use crate::almacen::capas::NombreDeCapa;
use crate::almacen::preferencias::{nombre_visible, Conjunto, Entrada};

/// Las entradas de una capa (`None` = base) en el orden del conjunto, con cabecera y recuento.
///
/// Cada entrada es `**#id · cuándo aplica**` y debajo su regla, con una línea en blanco entre
/// entradas: la forma de siempre del espejo, que no cambia con las capas. La base sin entradas da
/// el mensaje histórico de «no hay preferencias»; una capa del registro sin entradas lo dice con su
/// nombre. Una capa que no está en el registro tampoco tiene entradas y da el mismo texto de capa
/// vacía: pedir una inexistente es asunto de quien llama, que lo valida antes.
pub fn render_capa(conjunto: &Conjunto, capa: Option<&NombreDeCapa>) -> String {
    bloques_de_capa(conjunto, capa).concat()
}

/// [`render_capa`] en trozos, uno por entrada: unidos son el render entero. El título va con la
/// primera entrada para que un reparto en partes no lo deje solo.
fn bloques_de_capa(conjunto: &Conjunto, capa: Option<&NombreDeCapa>) -> Vec<String> {
    let titulo = titulo_de_capa(capa);
    let mut bloques = entradas_en_bloques(conjunto, capa);
    let n = bloques.len();
    match bloques.first_mut() {
        Some(primero) => primero.insert_str(0, &format!("**{titulo} ({n})**\n\n")),
        None => bloques.push(match capa {
            None => format!("**{titulo}**\n\n(no hay preferencias guardadas)"),
            Some(_) => format!("**{titulo}**\n\n(la capa no tiene entradas)"),
        }),
    }
    bloques
}

/// La capa base más el índice de las demás: lo que carga todo canal de arranque. Sin capas en el
/// registro es exactamente el render de la base (el índice vacío no aparece, ni su título).
pub fn render_base_e_indice(conjunto: &Conjunto) -> String {
    bloques_de_base_e_indice(conjunto).concat()
}

/// [`render_base_e_indice`] en trozos, como [`bloques_de_capa`]; el índice es el último.
fn bloques_de_base_e_indice(conjunto: &Conjunto) -> Vec<String> {
    let mut bloques = bloques_de_capa(conjunto, None);
    let indice = render_indice_de_capas(conjunto);
    if !indice.is_empty() {
        // La base acaba en salto de línea salvo cuando está vacía (mensaje de una línea): se
        // normaliza para que el índice siempre quede separado por UNA línea en blanco.
        let acaba_en_salto = bloques.last().is_some_and(|b| b.ends_with('\n'));
        bloques.push(format!(
            "{}{indice}",
            if acaba_en_salto { "\n" } else { "\n\n" }
        ));
    }
    bloques
}

/// Entradas del conjunto que pertenecen a `capa`, en orden canónico.
fn entradas_de<'a>(
    conjunto: &'a Conjunto,
    capa: Option<&'a NombreDeCapa>,
) -> impl Iterator<Item = &'a Entrada> {
    conjunto
        .entradas
        .iter()
        .filter(move |e| e.capa.as_ref() == capa)
}

/// Título de la capa: el de siempre para la base y con su nombre para las demás.
fn titulo_de_capa(capa: Option<&NombreDeCapa>) -> String {
    match capa {
        None => "🎯 Preferencias del usuario".to_string(),
        Some(c) => format!(
            "🎯 Preferencias del usuario · capa «{}»",
            nombre_visible(Some(c))
        ),
    }
}

/// Las entradas de la capa, una por bloque. Es la parte cuya longitud acota
/// [`crate::almacen::preferencias::medida_de_capa`]: la decoración de cada entrada (cabecera con
/// `#id`, separador y saltos) cabe en `SOBRECOSTE_POR_ENTRADA`.
fn entradas_en_bloques(conjunto: &Conjunto, capa: Option<&NombreDeCapa>) -> Vec<String> {
    entradas_de(conjunto, capa)
        .enumerate()
        .map(|(i, e)| {
            let separador = if i == 0 { "" } else { "\n" };
            format!("{separador}**#{} · {}**\n{}\n", e.id, e.trigger, e.lesson)
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod pruebas;
