//! Lo que se recuerda de los pendientes dentro de una sesión: cuáles se han dicho y si consta que el
//! asistente los dijo, si falta mirar a cuáles se parece lo que se pide y por cuáles se ha preguntado
//! ya. Dueño de las marcas `pendientes.*` de [`crate::almacen::marcas`] y de cuándo se olvidan.
//!
//! Son de la sesión, no de cada agente: van siempre en el contexto del principal.
//!
//! Puerta pública: [`Recuerdo`], [`Dichas`], [`Entrega`], [`contexto`], [`leer`], [`entregar`],
//! [`marcar`], [`parecido_mirado`], [`contexto_repuesto`], [`repaso_ofrecido`], [`repaso_retirado`],
//! [`anotar_vistos`], [`al_empezar`] y [`PREFIJO`].

use std::collections::HashMap;

use crate::almacen::marcas::{self, Agente, ContextoDeMarcas, Marca};
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::almacen::IdMemoria;
use crate::error::ErrorAlmacen;

/// Principio del nombre de todas estas marcas.
pub const PREFIJO: &str = "pendientes.";
const DICHAS: &str = "pendientes.dichas";
/// Está si el parecido con el mensaje sigue sin mirarse.
const PARECIDO: &str = "pendientes.parecido";
/// Está si, tras compactar, hay que volver a darle la lista al modelo.
const CONTEXTO: &str = "pendientes.contexto";
/// Está si con la lista se ofreció el repaso; su valor es el proyecto.
const REPASO: &str = "pendientes.repaso";
/// Una por pendiente por el que ya se ha preguntado; la fecha es la de la marca.
const VISTO: &str = "pendientes.visto.";

/// Una sesión que se reanuda pasado este tiempo cuenta como nueva para decir los pendientes.
const REANUDAR_CUENTA_COMO_NUEVA_MS: i64 = 4 * 60 * 60 * 1000;

/// Qué se sabe de la lista que se le dio al asistente para decirla.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entrega {
    /// Se le dio; falta ver si la dijo.
    Entregada,
    /// La dijo.
    Confirmada,
    /// No la dijo y se le ha vuelto a dar: no se insiste más.
    Repetida,
}

impl Entrega {
    const TODAS: [Entrega; 3] = [Entrega::Entregada, Entrega::Confirmada, Entrega::Repetida];

    fn como_texto(self) -> &'static str {
        match self {
            Entrega::Entregada => "entregada",
            Entrega::Confirmada => "confirmada",
            Entrega::Repetida => "repetida",
        }
    }
}

/// Los que había que decirle al usuario en esta sesión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dichas {
    /// En qué quedó.
    pub entrega: Entrega,
    /// Cuáles.
    pub ids: Vec<IdMemoria>,
}

/// Lo que la sesión recuerda de los pendientes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recuerdo {
    /// `None`: todavía no se ha dicho nada en esta sesión.
    pub dichas: Option<Dichas>,
    /// Falta mirar a cuáles se parece lo que pide el usuario.
    pub falta_parecido: bool,
    /// Hay que volver a dar la lista como contexto.
    pub falta_contexto: bool,
    /// En qué proyecto se ofreció el repaso con la lista, si se ofreció.
    pub repaso: Option<String>,
    /// Por cuáles se ha preguntado y cuándo.
    pub vistos: HashMap<IdMemoria, i64>,
}

/// El contexto de las marcas de `sesion`. `None` si el identificador no sirve.
pub fn contexto(sesion: &str) -> Option<ContextoDeMarcas> {
    ContextoDeMarcas::nuevo(sesion, Agente::Principal).ok()
}

fn interpretar_dichas(valor: &str) -> Option<Dichas> {
    let (entrega, ids) = valor.split_once(' ').unwrap_or((valor, ""));
    Some(Dichas {
        entrega: Entrega::TODAS
            .into_iter()
            .find(|e| e.como_texto() == entrega)?,
        ids: ids.split(',').filter_map(id_de_texto).collect(),
    })
}

fn id_de_texto(texto: &str) -> Option<IdMemoria> {
    IdMemoria::nuevo(texto.parse().ok()?).ok()
}

/// Lo que recuerda la sesión.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn leer(l: &Lectura<'_>, c: &ContextoDeMarcas) -> Result<Recuerdo, ErrorAlmacen> {
    let mut r = Recuerdo::default();
    for Marca {
        nombre,
        valor,
        creada_en,
    } in marcas::listar_con_prefijo(l, c, PREFIJO)?
    {
        match nombre.as_str() {
            DICHAS => r.dichas = interpretar_dichas(&valor),
            PARECIDO => r.falta_parecido = true,
            CONTEXTO => r.falta_contexto = true,
            REPASO => r.repaso = Some(valor),
            otra => {
                if let Some(id) = otra.strip_prefix(VISTO).and_then(id_de_texto) {
                    r.vistos.insert(id, creada_en);
                }
            }
        }
    }
    Ok(r)
}

fn poner_dichas(
    t: &Transaccion<'_>,
    c: &ContextoDeMarcas,
    entrega: Entrega,
    ids: &[IdMemoria],
) -> Result<(), ErrorAlmacen> {
    let ids: Vec<String> = ids.iter().map(ToString::to_string).collect();
    marcas::poner(
        t,
        c,
        DICHAS,
        &format!("{} {}", entrega.como_texto(), ids.join(",")),
    )
}

/// Se le ha dado la lista al asistente. `ids` son SOLO los que tiene que decir: si entraran los que se
/// le manda callar, al acabar el turno se le exigiría decirlos. Sin ninguno no hay nada que comprobar.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub fn entregar(
    t: &Transaccion<'_>,
    c: &ContextoDeMarcas,
    ids: &[IdMemoria],
    falta_parecido: bool,
) -> Result<(), ErrorAlmacen> {
    let entrega = if ids.is_empty() {
        Entrega::Confirmada
    } else {
        Entrega::Entregada
    };
    poner_dichas(t, c, entrega, ids)?;
    if falta_parecido {
        marcas::poner(t, c, PARECIDO, "")?;
    }
    Ok(())
}

/// Cambia en qué quedó la lista entregada.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub fn marcar(
    t: &Transaccion<'_>,
    c: &ContextoDeMarcas,
    dichas: &Dichas,
    entrega: Entrega,
) -> Result<(), ErrorAlmacen> {
    poner_dichas(t, c, entrega, &dichas.ids)
}

/// Ya se ha mirado a cuáles se parece lo que pide el usuario.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub fn parecido_mirado(t: &Transaccion<'_>, c: &ContextoDeMarcas) -> Result<(), ErrorAlmacen> {
    marcas::quitar(t, c, PARECIDO)
}

/// El modelo vuelve a tener la lista tras compactar.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub fn contexto_repuesto(t: &Transaccion<'_>, c: &ContextoDeMarcas) -> Result<(), ErrorAlmacen> {
    marcas::quitar(t, c, CONTEXTO)
}

/// Con la lista se ha ofrecido el repaso de `proyecto`.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub fn repaso_ofrecido(
    t: &Transaccion<'_>,
    c: &ContextoDeMarcas,
    proyecto: &str,
) -> Result<(), ErrorAlmacen> {
    marcas::poner(t, c, REPASO, proyecto)
}

/// El repaso ofrecido no llegó al usuario.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub fn repaso_retirado(t: &Transaccion<'_>, c: &ContextoDeMarcas) -> Result<(), ErrorAlmacen> {
    marcas::quitar(t, c, REPASO)
}

/// Se acaba de preguntar por `ids`.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub fn anotar_vistos(
    t: &Transaccion<'_>,
    c: &ContextoDeMarcas,
    ids: &[IdMemoria],
) -> Result<(), ErrorAlmacen> {
    for id in ids {
        marcas::poner(t, c, &format!("{VISTO}{id}"), "")?;
    }
    Ok(())
}

/// Qué se olvida cuando empieza una sesión con ese origen (`SessionStart`). Al compactar no se olvida
/// nada: si ya se dijeron, solo se le devuelven al modelo, porque el usuario está a mitad de algo.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite.
pub fn al_empezar(
    t: &Transaccion<'_>,
    c: &ContextoDeMarcas,
    origen: Option<&str>,
) -> Result<(), ErrorAlmacen> {
    let l = t.lectura();
    let puestas = marcas::listar_con_prefijo(&l, c, PREFIJO)?;
    let dichas = puestas.iter().find(|m| m.nombre == DICHAS);
    match origen {
        Some("startup" | "clear") => {}
        Some("compact") => {
            return match dichas {
                Some(_) => marcas::poner(t, c, CONTEXTO, ""),
                None => Ok(()),
            };
        }
        Some("resume")
            if dichas.is_some_and(|d| {
                l.ahora().saturating_sub(d.creada_en) > REANUDAR_CUENTA_COMO_NUEVA_MS
            }) => {}
        _ => return Ok(()),
    }
    for m in &puestas {
        marcas::quitar(t, c, &m.nombre)?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "pruebas_sesion.rs"]
mod pruebas;
