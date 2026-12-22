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
//! - [`antes_y_despues`]: lo que se enseña al usuario antes de confirmar un plan;
//! - [`frases`]: el corte en frases y su comparación.
//!
//! Puerta pública: [`render_capa`], [`render_base_e_indice`], [`render_indice_de_capas`],
//! [`render_antes_y_despues`] y [`acotar_respuesta`].

mod antes_y_despues;
mod frases;
mod indice;

pub use antes_y_despues::render_antes_y_despues;
pub use indice::render_indice_de_capas;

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
    let cuerpo = cuerpo_de_capa(conjunto, capa);
    let n = entradas_de(conjunto, capa).count();
    let titulo = titulo_de_capa(capa);
    if n == 0 {
        return match capa {
            None => format!("**{titulo}**\n\n(no hay preferencias guardadas)"),
            Some(_) => format!("**{titulo}**\n\n(la capa no tiene entradas)"),
        };
    }
    format!("**{titulo} ({n})**\n\n{cuerpo}")
}

/// La capa base más el índice de las demás: lo que carga todo canal de arranque. Sin capas en el
/// registro es exactamente el render de la base (el índice vacío no aparece, ni su título).
pub fn render_base_e_indice(conjunto: &Conjunto) -> String {
    let mut texto = render_capa(conjunto, None);
    let indice = render_indice_de_capas(conjunto);
    if !indice.is_empty() {
        // La base acaba en salto de línea salvo cuando está vacía (mensaje de una línea): se
        // normaliza para que el índice siempre quede separado por UNA línea en blanco.
        if !texto.ends_with('\n') {
            texto.push('\n');
        }
        texto.push('\n');
        texto.push_str(&indice);
    }
    texto
}

/// Recorta `texto` a `tope` caracteres para que ninguna respuesta pase del tope de capa (por encima,
/// Claude Code desvía la respuesta a un fichero y el modelo no la lee). Corta en un salto de línea
/// y añade el aviso; devuelve también si recortó, porque una lectura recortada NO cuenta como
/// repaso (el modelo no ha visto la capa entera).
///
/// Solo actúa con una capa que YA estaba por encima del tope (el tope se impone al crecer, no a lo
/// que existía antes); con el motor en uso normal no recorta nunca.
pub fn acotar_respuesta(texto: String, tope: usize) -> (String, bool) {
    if texto.chars().count() <= tope {
        return (texto, false);
    }
    let aviso = format!(
        "\n\n[Respuesta recortada: supera el tope de {tope} caracteres. Pide al usuario que reduzca la capa desde el panel o la extensión.]"
    );
    let cabida = tope.saturating_sub(aviso.chars().count());
    let corte = texto
        .char_indices()
        .nth(cabida)
        .map_or(texto.len(), |(i, _)| i);
    let hasta = texto[..corte].rfind('\n').unwrap_or(corte);
    (format!("{}{aviso}", &texto[..hasta]), true)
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

/// Las entradas de la capa, una tras otra. Es la parte cuya longitud acota
/// [`crate::almacen::preferencias::medida_de_capa`]: la decoración de cada entrada (cabecera con
/// `#id`, separador y saltos) cabe en `SOBRECOSTE_POR_ENTRADA`, y por eso una capa que pasa el tope
/// al medirla no puede pasarlo al renderizarla.
fn cuerpo_de_capa(conjunto: &Conjunto, capa: Option<&NombreDeCapa>) -> String {
    let mut lineas: Vec<String> = Vec::new();
    for e in entradas_de(conjunto, capa) {
        lineas.push(format!("**#{} · {}**", e.id, e.trigger));
        lineas.push(e.lesson.clone());
        lineas.push(String::new());
    }
    lineas.join("\n")
}

#[cfg(test)]
pub(crate) mod pruebas;
