//! Propuestas de cambio pendientes de confirmar: la tabla `preferencias_propuestas`.
//!
//! Es el ÚNICO sitio que la toca. Una propuesta es un plan ya validado y simulado que el modelo
//! ha enseñado al usuario y espera su sí: no cambia el conjunto hasta que [`confirmar`] la aplica
//! (spec §7.2, criterio 8). Reglas, cada una con su porqué:
//!
//! - **Una viva por sesión MCP.** El índice único de la tabla lo impone; [`guardar`] borra antes la
//!   anterior de la sesión, de modo que una propuesta nueva pisa a la vieja y el token viejo deja
//!   de valer (el usuario nunca puede confirmar por error un plan que el modelo ya descartó).
//! - **Caduca a las 24 h** ([`VIGENCIA_MS`]): un «sí» de ayer no puede aplicar un plan pensado
//!   sobre un conjunto que ya habrá cambiado. Se podan al guardar la siguiente, sin temporizador.
//! - **El token es secreto y no adivinable** (UUID v4 del sistema). Confirmar exige el token, no
//!   la sesión: el token es la prueba de que se vio la propuesta.
//! - **Confirmar es un solo acto.** Aplica con la revisión base de la propuesta (si otra escritura
//!   la dejó antigua, [`aplicar`] la rechaza y la propuesta queda sin tocar) y borra la fila en la
//!   misma transacción.
//!
//! Puerta pública: [`Propuesta`], [`Propuesto`], [`VIGENCIA_MS`], [`proponer`], [`guardar`], [`leer`],
//! [`confirmar`].

use super::textos::Resumen;
use super::{
    aplicar, error, incoherencia, leer_conjunto, preparar, revision_vigente, Aplicado, Conjunto,
    Origen, Plan, Revision, Simulacion,
};
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::cifra::uuid_v4;
use crate::error::{ErrorAlmacen, MotivoPreferencias};
use crate::json;

/// Vigencia de una propuesta: 24 h en milisegundos.
pub const VIGENCIA_MS: i64 = 24 * 60 * 60 * 1000;

/// Tamaño máximo del token que se acepta de fuera (un UUID mide 36): acota la entrada no fiable.
const TOKEN_MAX: usize = 128;

const INSERTAR: &str = "INSERT INTO preferencias_propuestas (token, sesion_mcp, revision_base, plan, resumen, creada_en) VALUES (?1, ?2, ?3, ?4, ?5, ?6)";
const BORRAR_DE_SESION: &str = "DELETE FROM preferencias_propuestas WHERE sesion_mcp = ?1";
const PODAR: &str = "DELETE FROM preferencias_propuestas WHERE creada_en < ?1";
const LEER: &str = "SELECT sesion_mcp, revision_base, plan, resumen, creada_en FROM preferencias_propuestas WHERE token = ?1";
const BORRAR: &str = "DELETE FROM preferencias_propuestas WHERE token = ?1";

/// Una propuesta guardada, ya interpretada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Propuesta {
    /// Token que la identifica y que el usuario confirma.
    pub token: String,
    /// Sesión MCP que la hizo.
    pub sesion_mcp: String,
    /// Revisión del conjunto sobre la que se pensó.
    pub revision_base: Revision,
    /// El plan.
    pub plan: Plan,
    /// Resumen que llevará la revisión si se aplica.
    pub resumen: Resumen,
    /// Instante de creación, ms desde la época.
    pub creada_en: i64,
}

/// Guarda `plan` como la propuesta viva de `sesion_mcp`, sustituyendo la anterior de esa sesión y
/// podando de paso las caducadas. Devuelve la propuesta con su token.
///
/// No comprueba el plan: quien llama ya lo preparó contra el conjunto (`preparar`) y comprobó el
/// repaso; aquí solo se persiste.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite o el sistema no da bytes aleatorios para el token (nunca se
/// usa un token predecible).
pub fn guardar(
    t: &Transaccion<'_>,
    sesion_mcp: &str,
    revision_base: Revision,
    plan: &Plan,
    resumen: &Resumen,
) -> Result<Propuesta, ErrorAlmacen> {
    let ahora = t.lectura().ahora();
    let token = uuid_v4().map_err(|e| incoherencia(format!("sin token aleatorio: {e}")))?;
    let texto_plan = json::escribir(&plan.a_json())
        .map_err(|e| incoherencia(format!("no se pudo serializar la propuesta: {e}")))?;
    let c = t.conexion();
    c.preparar(PODAR)?
        .ejecutar(&[&ahora.saturating_sub(VIGENCIA_MS)])?;
    c.preparar(BORRAR_DE_SESION)?.ejecutar(&[&sesion_mcp])?;
    c.preparar(INSERTAR)?.ejecutar(&[
        &token,
        &sesion_mcp,
        &revision_base.valor(),
        &texto_plan,
        &resumen.como_texto(),
        &ahora,
    ])?;
    Ok(Propuesta {
        token,
        sesion_mcp: sesion_mcp.to_owned(),
        revision_base,
        plan: plan.clone(),
        resumen: resumen.clone(),
        creada_en: ahora,
    })
}

/// La propuesta con ese token, caducada o no (quien decide qué hacer con una caducada es
/// [`confirmar`]).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite; [`MotivoPreferencias::PropuestaCorrupta`] si la fila no se
/// puede interpretar.
pub fn leer(l: &Lectura<'_>, token: &str) -> Result<Option<Propuesta>, ErrorAlmacen> {
    if token.is_empty() || token.chars().count() > TOKEN_MAX {
        return Ok(None);
    }
    let fila = l.conexion().preparar(LEER)?.una(&[&token], |f| {
        Ok((
            f.texto(0)?.to_owned(),
            f.entero(1)?,
            f.texto(2)?.to_owned(),
            f.texto(3)?.to_owned(),
            f.entero(4)?,
        ))
    })?;
    let Some((sesion_mcp, base, plan, resumen, creada_en)) = fila else {
        return Ok(None);
    };
    let corrupta = |detalle: String| error(MotivoPreferencias::PropuestaCorrupta { detalle });
    let plan = json::leer(&plan)
        .map_err(|e| corrupta(e.to_string()))
        .and_then(|v| Plan::desde_json(&v).map_err(|e| corrupta(e.to_string())))?;
    Ok(Some(Propuesta {
        token: token.to_owned(),
        sesion_mcp,
        revision_base: Revision::nueva(base).map_err(|e| corrupta(e.to_string()))?,
        plan,
        resumen: Resumen::nuevo(&resumen).map_err(|e| corrupta(e.to_string()))?,
        creada_en,
    }))
}

/// Confirma la propuesta `token`: la aplica con su revisión base y el origen
/// [`Origen::Modelo`], y la borra.
///
/// # Errors
///
/// [`MotivoPreferencias::PropuestaNoExiste`] si no hay ninguna con ese token;
/// [`MotivoPreferencias::PropuestaCaducada`] si pasó su vigencia;
/// [`MotivoPreferencias::RevisionAntigua`] si el conjunto cambió desde que se propuso (otra
/// escritura llegó antes: hay que volver a leer y proponer); los de [`aplicar`].
pub fn confirmar(t: &mut Transaccion<'_>, token: &str) -> Result<Aplicado, ErrorAlmacen> {
    let ahora = t.lectura().ahora();
    let propuesta =
        leer(&t.lectura(), token)?.ok_or_else(|| error(MotivoPreferencias::PropuestaNoExiste))?;
    if ahora.saturating_sub(propuesta.creada_en) > VIGENCIA_MS {
        return Err(error(MotivoPreferencias::PropuestaCaducada {
            horas: VIGENCIA_MS / (60 * 60 * 1000),
        }));
    }
    let aplicado = aplicar(
        t,
        &propuesta.plan,
        propuesta.revision_base,
        Origen::Modelo,
        &propuesta.resumen,
    )?;
    t.conexion().preparar(BORRAR)?.ejecutar(&[&token])?;
    Ok(aplicado)
}

/// Lo que deja [`proponer`]: la propuesta guardada y lo que hace falta para ENSEÑARLA (el conjunto
/// de partida y la simulación, con los que el render compone el «antes y después»).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Propuesto {
    /// La propuesta guardada, con su token.
    pub propuesta: Propuesta,
    /// El conjunto sobre el que se simuló.
    pub antes: Conjunto,
    /// Resultado de simular el plan.
    pub simulacion: Simulacion,
}

/// Valida y guarda `plan` como propuesta de `sesion_mcp`, sin aplicarlo (criterio 8: proponer no
/// modifica el conjunto). Orden de las comprobaciones, el de la spec §7.2: primero que `revision`
/// sea la vigente (otra sesión pudo guardar: hay que volver a leer), después que la sesión haya
/// repasado todas las capas (`repasado`, que pone quien guarda el estado de la sesión) y por
/// último la validación y simulación del plan contra la base.
///
/// Quien llama la envuelve en UNA transacción: si después rechaza el resultado (por ejemplo, un
/// texto demasiado grande para enseñarlo entero), al deshacerla no queda propuesta.
///
/// # Errors
///
/// [`MotivoPreferencias::RevisionAntigua`]; el de `repasado`
/// ([`MotivoPreferencias::CapasSinRepasar`]); los de [`preparar`]; los de [`guardar`].
pub fn proponer(
    t: &Transaccion<'_>,
    sesion_mcp: &str,
    revision: Revision,
    plan: &Plan,
    resumen: &Resumen,
    repasado: impl FnOnce(&Conjunto) -> Result<(), ErrorAlmacen>,
) -> Result<Propuesto, ErrorAlmacen> {
    let vigente = revision_vigente(&t.lectura())?;
    if vigente != revision {
        return Err(error(MotivoPreferencias::RevisionAntigua {
            esperada: revision.valor(),
            vigente: vigente.valor(),
        }));
    }
    repasado(&leer_conjunto(&t.lectura())?)?;
    let (antes, simulacion) = preparar(&t.lectura(), plan)?;
    let propuesta = guardar(t, sesion_mcp, revision, plan, resumen)?;
    Ok(Propuesto {
        propuesta,
        antes,
        simulacion,
    })
}
