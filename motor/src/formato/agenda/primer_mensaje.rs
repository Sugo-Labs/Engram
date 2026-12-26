//! Lo que recibe el modelo con el primer mensaje del usuario: los pendientes que tiene que decirle,
//! las notas que comprueba él y el resto de la lista, para que reconozca lo que le pidan. Recibe lo
//! elegido por [`crate::pendientes::eleccion`]: aquí solo se escribe.
//!
//! Todo el bloque cabe en [`TOPE_DEL_BLOQUE`]. Lo que se recorta son los detalles y el final del resto,
//! nunca las órdenes ni un pendiente que haya que decir.
//!
//! Puerta pública (la reexporta [`super`]): [`render_primer_mensaje`], [`render_tras_compactar`],
//! [`render_parecidos`] y [`TOPE_DEL_BLOQUE`].

use super::etiqueta_temporal;
use super::lista::linea_de_condicion;
use crate::almacen::modelo::Situacion;
use crate::almacen::pendientes::cierre::Cierre;
use crate::almacen::pendientes::estado::Espera;
use crate::compat_js::longitud_utf16;
use crate::pendientes::cercania::Nivel;
use crate::pendientes::eleccion::{Candidato, Dicho, Eleccion, Titular};

/// Lo que ocupa el bloque como mucho, en unidades UTF-16.
pub const TOPE_DEL_BLOQUE: usize = 6_000;
/// Cuántos títulos del resto se enseñan.
const RESTO_VISIBLE: usize = 40;
/// Lo que se guarda para la línea «y N más».
const HUECO_DE_LOS_QUE_FALTAN: usize = 60;

const CABECERA: &str = "📋 PENDIENTES DE ESTE PROYECTO: la lista es del usuario y de todos los modelos; díselos en esta respuesta";
const COMO_DECIRLOS: &str = "CÓMO DECIRLOS: en una lista corta con su #id, en el idioma del usuario. Di también, si vienen, las líneas que la cierran: cuántos más hay y la pregunta del repaso (si acepta, `pending` con `op: \"review\"`). Si ya ha pedido algo, atiéndelo en este mismo turno y deja la lista al final. No los comentes (salvo la pregunta que alguna línea pida) ni los empieces por tu cuenta.";
const COMPRUEBA_SI_ES_ESTE: &str = "Comprueba si lo que te pide es alguno de estos. Si lo es, trabaja sobre él (no crees otro) y ciérralo o corrígelo al acabar.";
const CABECERA_PARA_TI: &str = "PARA TI: notas con condición (no las digas)";
const ORDEN_PARA_TI: &str = "Comprueba lo que puedas ver sin molestar. Si la condición ya se cumple, díselo al usuario en una línea y hazlo si entra en lo que ha pedido o autorizado; si no, sigue y no las menciones.";
const CABECERA_DEL_RESTO: &str = "EL RESTO DE LA LISTA (para que los reconozcas; no los digas)";
const CABECERA_DE_SOLO_EL_RESTO: &str = "📋 PENDIENTES DE ESTE PROYECTO: hoy no toca decir ninguno (para que los reconozcas; no los digas)";
const MIRA_SI_ES_ALGUNO: &str = "Mira si lo que te piden, o lo que acabes haciendo, es alguno de la lista; si lo es, trabaja sobre él y no crees otro.";
const TITULAR_DE_OTROS_PROYECTOS: &str = "De otros proyectos, se parecen a lo que pides";
const CABECERA_TRAS_COMPACTAR: &str = "📋 PENDIENTES DE ESTE PROYECTO (contexto tras compactar: el usuario ya los ha oído, no se los digas)";
const CABECERA_DE_PARECIDOS: &str =
    "📋 PENDIENTES QUE SE PARECEN A LO QUE PIDE EL USUARIO (contexto: no los digas)";

fn cabe(texto: &str, mas: &str, reserva: usize) -> bool {
    longitud_utf16(texto) + longitud_utf16(mas) + reserva < TOPE_DEL_BLOQUE
}

fn anadir(texto: &mut String, linea: &str) {
    texto.push('\n');
    texto.push_str(linea);
}

/// «Pendientes de Web». Con varios proyectos no lleva nombre: cada línea dice el suyo.
fn titular(de: Titular<'_>, carpeta: Option<&str>) -> String {
    let nombre = match de {
        Titular::Proyecto(p) => Some(p),
        Titular::Carpeta => carpeta,
        Titular::Varios => None,
    };
    nombre.map_or_else(
        || "Pendientes".to_string(),
        |n| format!("Pendientes de {n}"),
    )
}

/// `#id · título` y, si no es del propio proyecto, de cuál es.
fn con_proyecto(c: &Candidato) -> String {
    let mut linea = format!("#{} · {}", c.fila.id, c.fila.trigger);
    if let Some(p) = c
        .fila
        .project_scope
        .as_deref()
        .filter(|_| c.nivel != Nivel::Propio)
    {
        linea.push_str(&format!(" · «{p}»"));
    }
    linea
}

fn relevo(c: &Candidato) -> String {
    c.relevo
        .as_ref()
        .map_or_else(String::new, |r| match r.cierre {
            Cierre::Hecho => format!(" · ya toca: se cerró #{}", r.anterior),
            Cierre::Descartado => format!(
                " · #{} se descartó: pregúntale si sigue teniendo sentido",
                r.anterior
            ),
        })
}

/// La línea de uno que se le dice al usuario.
pub(super) fn linea_dicha(d: &Dicho<'_>, ahora: i64) -> String {
    let c = d.candidato;
    let mut linea = con_proyecto(c);
    linea.push_str(&relevo(c));
    if c.fila.due_at.is_some() {
        linea.push_str(&format!(" · {}", etiqueta_temporal(&c.fila, ahora)));
    }
    if c.fila.espera == Espera::Usuario {
        linea.push_str(" · espera respuesta suya");
    }
    if d.preguntar {
        linea.push_str(&format!(
            " · van {} veces: pregúntale si lo pospone (y hasta cuándo) o lo descarta",
            c.fila.veces_dicha
        ));
    }
    linea
}

/// La línea de uno que solo hay que reconocer: su título y qué falta para que toque.
fn linea_de_resto(c: &Candidato, ahora: i64) -> String {
    let mut linea = format!("#{} · {}", c.fila.id, c.fila.trigger);
    if let Situacion::EnEspera(anterior) = c.fila.situacion() {
        linea.push_str(&format!(" · después de #{anterior}"));
    }
    if let Some(condicion) = &c.fila.condicion {
        linea.push_str(&format!(" · {}", linea_de_condicion(condicion)));
    }
    if c.fila.pospuesta_en(ahora) {
        linea.push_str(" · pospuesto");
    }
    linea
}

/// El detalle de los que se parecen a lo que pide el usuario, con la orden de comprobarlo. Un detalle
/// que no cabe se omite: con `pending list` se lee.
fn seccion_de_parecidos<'a>(
    texto: &mut String,
    parecidos: impl IntoIterator<Item = &'a Candidato>,
    reserva: usize,
) {
    let mut alguno = false;
    for c in parecidos {
        let f = &c.fila;
        if !alguno {
            texto.push_str("\n\nSE PARECEN A LO QUE PIDE:");
            alguno = true;
        }
        let con_detalle = format!("#{} · {}", f.id, f.lesson);
        let sin_detalle = format!("#{}", f.id);
        let linea = if f.lesson != f.trigger && cabe(texto, &con_detalle, reserva) {
            con_detalle
        } else {
            sin_detalle
        };
        anadir(texto, &linea);
    }
    if alguno {
        anadir(texto, COMPRUEBA_SI_ES_ESTE);
    }
}

fn seccion_para_ti(notas: &[&Candidato]) -> String {
    if notas.is_empty() {
        return String::new();
    }
    let mut s = format!("\n\n{CABECERA_PARA_TI}");
    for c in notas {
        let condicion = c.fila.condicion.as_deref().unwrap_or_default();
        anadir(
            &mut s,
            &format!(
                "{} · {}{}",
                con_proyecto(c),
                linea_de_condicion(condicion),
                relevo(c)
            ),
        );
    }
    anadir(&mut s, ORDEN_PARA_TI);
    s
}

/// Añade las líneas que quepan y, si falta alguna, cuántas.
fn anadir_las_que_quepan(texto: &mut String, resto: &[&Candidato], ahora: i64, reserva: usize) {
    let mut puestas = 0usize;
    for c in resto.iter().take(RESTO_VISIBLE) {
        let linea = linea_de_resto(c, ahora);
        if !cabe(texto, &linea, reserva + HUECO_DE_LOS_QUE_FALTAN) {
            break;
        }
        anadir(texto, &linea);
        puestas += 1;
    }
    if puestas < resto.len() {
        anadir(
            texto,
            &format!("(y {} más: `pending list`)", resto.len() - puestas),
        );
    }
}

/// El bloque del primer mensaje; vacío si no hay ningún pendiente. Si hoy no toca ninguno, los da igual
/// para que el modelo no apunte otra vez uno que ya está. `carpeta` es el nombre de la carpeta de la
/// sesión.
pub fn render_primer_mensaje(e: &Eleccion<'_>, carpeta: Option<&str>, ahora: i64) -> String {
    let mut texto = String::new();
    let para_ti = seccion_para_ti(&e.para_ti);
    let reserva_del_resto =
        longitud_utf16(CABECERA_DEL_RESTO) + longitud_utf16(MIRA_SI_ES_ALGUNO) + 4;
    if !e.dichos.is_empty() {
        let de_aqui = e
            .dichos
            .iter()
            .filter(|d| d.candidato.nivel.es_cercano())
            .count();
        texto.push_str(CABECERA);
        texto.push_str("\n\n");
        if de_aqui == 0 {
            texto.push_str(TITULAR_DE_OTROS_PROYECTOS);
        } else {
            let titular = titular(e.titular, carpeta);
            texto.push_str(&format!("{titular} ({de_aqui} de {})", e.total));
        }
        for d in &e.dichos {
            anadir(&mut texto, &linea_dicha(d, ahora));
        }
        let faltan = e.total.saturating_sub(de_aqui);
        if faltan > 0 {
            let cuantos = if de_aqui == 0 {
                format!("de este proyecto hay {faltan}")
            } else {
                format!("y {faltan} más")
            };
            anadir(
                &mut texto,
                &format!("{cuantos}: pídeme «todos los pendientes»"),
            );
        }
        if let Some(atrasados) = e.repaso {
            anadir(
                &mut texto,
                &format!("Tienes {atrasados} pendientes de hace más de dos semanas sin repasar. ¿Los repaso?"),
            );
        }
        texto.push_str("\n\n");
        texto.push_str(COMO_DECIRLOS);
        let parecidos = e
            .dichos
            .iter()
            .map(|d| d.candidato)
            .filter(|c| c.parecido.is_some());
        let reserva =
            longitud_utf16(&para_ti) + longitud_utf16(COMPRUEBA_SI_ES_ESTE) + reserva_del_resto;
        seccion_de_parecidos(&mut texto, parecidos, reserva + HUECO_DE_LOS_QUE_FALTAN);
    }
    texto.push_str(&para_ti);
    if texto.is_empty() && e.resto.is_empty() {
        return texto;
    }
    if !e.resto.is_empty() {
        if texto.is_empty() {
            texto.push_str(CABECERA_DE_SOLO_EL_RESTO);
        } else {
            texto.push_str("\n\n");
            texto.push_str(CABECERA_DEL_RESTO);
        }
        anadir_las_que_quepan(
            &mut texto,
            &e.resto,
            ahora,
            longitud_utf16(MIRA_SI_ES_ALGUNO) + 1,
        );
    }
    // Con parecidos ya va COMPRUEBA_SI_ES_ESTE, que pide lo mismo.
    if e.dichos.iter().all(|d| d.candidato.parecido.is_none()) {
        if e.resto.is_empty() {
            texto.push('\n');
        }
        anadir(&mut texto, MIRA_SI_ES_ALGUNO);
    }
    texto.trim_start().to_string()
}

/// La lista otra vez, solo para el modelo: al compactar la ha perdido y el usuario ya la oyó.
pub fn render_tras_compactar(e: &Eleccion<'_>, carpeta: Option<&str>, ahora: i64) -> String {
    let lista: Vec<&Candidato> = e
        .dichos
        .iter()
        .map(|d| d.candidato)
        .chain(e.resto.iter().copied())
        .collect();
    let para_ti = seccion_para_ti(&e.para_ti);
    if lista.is_empty() && para_ti.is_empty() {
        return String::new();
    }
    let mut texto = CABECERA_TRAS_COMPACTAR.to_string();
    if !lista.is_empty() {
        texto.push_str("\n\n");
        texto.push_str(&format!("{} ({})", titular(e.titular, carpeta), e.total));
        let reserva = longitud_utf16(&para_ti) + longitud_utf16(MIRA_SI_ES_ALGUNO) + 2;
        anadir_las_que_quepan(&mut texto, &lista, ahora, reserva);
    }
    texto.push_str(&para_ti);
    texto.push_str("\n\n");
    texto.push_str(MIRA_SI_ES_ALGUNO);
    texto
}

/// Los que se parecen a lo que pide el usuario cuando la lista ya se dijo; vacío si no hay ninguno.
pub fn render_parecidos(parecidos: &[&Candidato]) -> String {
    if parecidos.is_empty() {
        return String::new();
    }
    let mut texto = CABECERA_DE_PARECIDOS.to_string();
    for c in parecidos {
        anadir(&mut texto, &con_proyecto(c));
        if let Some(condicion) = &c.fila.condicion {
            texto.push_str(&format!(" · {}", linea_de_condicion(condicion)));
        }
        if c.fila.lesson != c.fila.trigger {
            anadir(&mut texto, &format!("↳ {}", c.fila.lesson));
        }
    }
    anadir(&mut texto, COMPRUEBA_SI_ES_ESTE);
    texto
}

#[cfg(test)]
#[path = "pruebas_primer_mensaje.rs"]
mod pruebas;
