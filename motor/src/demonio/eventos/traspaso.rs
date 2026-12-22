//! El traspaso (handoff) de la sesión anterior: entero en el arranque si cabe; si no, el arranque lo
//! anuncia en una línea y el siguiente mensaje del usuario lo lleva entero, una vez.
//!
//! Lo que falta por entregar se recuerda en una marca de la sesión que guarda SOLO de qué proyecto es:
//! el texto se relee al entregarlo, así que llega el vigente y uno borrado o caducado no llega. Cada
//! arranque pone o quita la marca según lo que acaba de decir: nunca sobrevive la de otro anterior.
//!
//! Es contexto de trabajo para el modelo, no algo que decirle al usuario: llega también a las sesiones
//! que lanza un programa y no lo apaga el interruptor de los pendientes.
//!
//! Los textos son de [`crate::formato::agenda`]; la fila y su plazo, de
//! [`crate::almacen::pendientes::handoff`]. Un fallo se anota y no rompe ni el arranque ni el turno.
//!
//! Puerta pública (dentro de los eventos): [`seccion_del_arranque`] y [`entregar`].

use super::arranque::{Arranque, SEPARADOR, TOPE_DE_SALIDA};
use super::prompt::TURNO_SIN_SESION;
use super::EntornoEvento;
use crate::almacen::marcas::{self, Agente, ContextoDeMarcas};
use crate::almacen::pendientes::handoff::{leer_handoff_vivo, listar_handoffs_vivos};
use crate::compat_js::longitud_utf16;
use crate::error::ErrorAlmacen;
use crate::formato::agenda::{
    bloque_de_traspaso, linea_de_otros_traspasos, linea_de_traspaso_anunciado,
    LINEA_DE_TRASPASO_QUE_NO_CABE,
};
use crate::herramientas::contexto::Base;
use crate::hooks::antigravity::CONVERSACION_DESCONOCIDA;
use crate::hooks::palabras_usuario::lo_escribe_el_cliente;

/// Está si el arranque anunció el traspaso y falta entregarlo. Su valor es el proyecto (vacío si no
/// hay) y no se recalcula al entregar: la carpeta de la sesión puede haber cambiado desde el anuncio.
const POR_ENTREGAR: &str = "traspaso.por_entregar";
/// Proyectos que se nombran en la línea de los traspasos de otros proyectos.
const PROYECTOS_NOMBRADOS: usize = 3;

/// Las marcas de `sesion`. `None` si el evento no dice cuál es: el nombre por defecto lo comparten
/// todas y el traspaso de una acabaría en otra.
fn contexto(sesion: &str) -> Option<ContextoDeMarcas> {
    if [CONVERSACION_DESCONOCIDA, TURNO_SIN_SESION].contains(&sesion) {
        return None;
    }
    ContextoDeMarcas::nuevo(sesion, Agente::Principal).ok()
}

/// `texto` precedido del separador, o `None` si no cabe bajo el tope detrás de `previo`.
fn si_cabe(previo: &str, texto: &str) -> Option<String> {
    let trozo = format!("{SEPARADOR}{texto}");
    (longitud_utf16(previo) + longitud_utf16(&trozo) <= TOPE_DE_SALIDA).then_some(trozo)
}

/// Lo que dice el arranque del traspaso, detrás de `previo` y con su separador: entero si cabe; si no,
/// su anuncio; si el proyecto no tiene y otros sí, una línea con ellos (el ámbito del cliente puede no
/// ser el que lo guardó). Vacío si no hay nada que decir o no cabe ni la línea.
pub(super) fn seccion_del_arranque<B: Base>(
    e: &EntornoEvento<'_, B>,
    a: &Arranque<'_>,
    ambito: Option<&str>,
    previo: &str,
) -> String {
    componer(e, a, ambito, previo).unwrap_or_else(|x| {
        e.avisar(format!(
            "[SessionStartHandler] warn: bloque de handoff omitido: {}",
            x.mensaje_cliente()
        ));
        String::new()
    })
}

fn componer<B: Base>(
    e: &EntornoEvento<'_, B>,
    a: &Arranque<'_>,
    ambito: Option<&str>,
    previo: &str,
) -> Result<String, ErrorAlmacen> {
    let (ahora, ttl) = (e.ahora, e.herramientas.ttl_handoff_ms);
    let (propio, vivos) = e.base.con(|x| {
        x.leer(|l| {
            let propio = leer_handoff_vivo(l, ambito, ahora, ttl)?;
            let vivos = if propio.is_none() {
                listar_handoffs_vivos(l, ahora, ttl)?
            } else {
                Vec::new()
            };
            Ok((propio, vivos))
        })
    })?;
    let Some(h) = propio else {
        recordar(e, &a.session_id, None);
        return Ok(linea_de_otros_traspasos(&vivos, PROYECTOS_NOMBRADOS)
            .and_then(|linea| si_cabe(previo, &linea))
            .unwrap_or_default());
    };
    let bloque = bloque_de_traspaso(&h);
    // El carril sin tope lo lleva entero siempre: su bloque de turno se descarta al acabar el turno, y
    // entregado ahí se perdería.
    let entero = if a.prefs_inline {
        Some(format!("{SEPARADOR}{bloque}"))
    } else {
        si_cabe(previo, &bloque)
    };
    if let Some(entero) = entero {
        recordar(e, &a.session_id, None);
        return Ok(entero);
    }
    // Sin marca no se promete: solo queda decir cómo leerlo.
    let anuncio = recordar(e, &a.session_id, Some(ambito.unwrap_or_default()))
        .then(|| si_cabe(previo, &linea_de_traspaso_anunciado(&h)))
        .flatten();
    Ok(anuncio
        .or_else(|| si_cabe(previo, LINEA_DE_TRASPASO_QUE_NO_CABE))
        .unwrap_or_default())
}

/// Deja apuntado el proyecto cuyo traspaso falta por entregar, o que no falta ninguno. `false` si no se
/// ha podido.
fn recordar<B: Base>(e: &EntornoEvento<'_, B>, sesion: &str, proyecto: Option<&str>) -> bool {
    let Some(c) = contexto(sesion) else {
        return false;
    };
    let hecho = e.base.con(|a| {
        a.escribir(|t| match proyecto {
            Some(p) => marcas::poner(t, &c, POR_ENTREGAR, p),
            None => marcas::quitar(t, &c, POR_ENTREGAR),
        })
    });
    if let Err(x) = &hecho {
        e.avisar(format!("[traspaso] al anotar lo que falta: {x}"));
    }
    hecho.is_ok()
}

/// El traspaso que el arranque dejó anunciado, entero, o vacío si no falta ninguno. Espera a otro
/// mensaje si no cabe en `hueco` (unidades UTF-16) o si `mensaje` lo escribe el propio cliente.
pub(super) fn entregar<B: Base>(
    e: &EntornoEvento<'_, B>,
    sesion: &str,
    mensaje: &str,
    hueco: usize,
) -> String {
    let Some(c) = contexto(sesion).filter(|_| !lo_escribe_el_cliente(mensaje)) else {
        return String::new();
    };
    let (ahora, ttl) = (e.ahora, e.herramientas.ttl_handoff_ms);
    let hecho = e.base.con(|a| {
        let Some(proyecto) = a.leer(|l| marcas::leer(l, &c, POR_ENTREGAR))? else {
            return Ok(String::new());
        };
        let ambito = Some(proyecto.as_str()).filter(|p| !p.is_empty());
        let texto = a
            .leer(|l| leer_handoff_vivo(l, ambito, ahora, ttl))?
            .map(|h| bloque_de_traspaso(&h))
            .unwrap_or_default();
        if longitud_utf16(&texto) > hueco {
            return Ok(String::new());
        }
        a.escribir(|t| marcas::quitar(t, &c, POR_ENTREGAR))?;
        Ok(texto)
    });
    hecho.unwrap_or_else(|x| {
        e.avisar(format!("[traspaso] al entregarlo: {x}"));
        String::new()
    })
}
