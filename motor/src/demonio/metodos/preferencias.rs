//! La PUERTA HUMANA de las preferencias: `admin.preferenciasAplicar` (spec §7.4).
//!
//! Para las escrituras que hace el usuario EN PERSONA (la extensión de VS Code; el panel entra por
//! las rutas REST, que comparten [`aplicar_en_persona`]). Acepta el mismo plan que `set_preference`
//! y pasa por el mismo dueño ([`crate::almacen::preferencias`]: validación, cuentas, instantánea y
//! revisión nueva), pero SIN repaso ni propuesta: quien pulsa «borrar» sobre una fila que está
//! viendo ya ha decidido, y exigirle que repase las capas como al modelo sería absurdo. Lo que sí
//! queda es el rastro: la revisión lleva su origen (`panel` o `extension`) y se puede restaurar.
//!
//! Por qué un método del demonio y no las herramientas del modelo: la extensión llamaba a
//! `set_preference`, `edit_preference` y `delete_preference`, y ahora que escribir con ellas exige
//! repaso y confirmación, una acción humana no puede pasar por ese embudo ni, peor, hacerse pasar
//! por el modelo.
//!
//! Parámetros: `plan` (lista de operaciones, obligatorio), `origen` (`"panel"` o `"extension"`,
//! obligatorio), `revision` (entero opcional: si viene se exige que sea la vigente; si no, se aplica
//! sobre la vigente en la misma transacción) y `resumen` (texto opcional; por defecto, la
//! descripción del plan). Respuesta: `{revision}` con la revisión nueva.
//!
//! Es también el dueño de cómo se cuentan las capas a una interfaz ([`capas_a_json`]), que REST y
//! `admin.snapshot` comparten.
//!
//! Puerta pública: [`aplicar`], [`aplicar_en_persona`] y [`capas_a_json`].

use super::herramienta::regenerar_espejo;
use crate::almacen::capas::{Capa, CAPA_BASE};
use crate::almacen::preferencias::{
    aplicar_en_persona as aplicar_en_la_base, Aplicado, Origen, Plan, Resumen, Revision,
};
use crate::compat_js::es_entero_js;
use crate::demonio::estado::Estado;
use crate::demonio::reparto::{Peticion, Resultado};
use crate::error::{ErrorAlmacen, ErrorTuberia};
use crate::json::{objeto, Valor};

/// Las capas en el orden canónico (la base primero y luego `capas`, ya por nombre), cada una como
/// `{nombre, cuando, ficheros}`. La base no tiene fila en el registro: va con `cuando` nulo, porque
/// se carga siempre, y sin ficheros.
pub(in crate::demonio) fn capas_a_json(capas: &[Capa]) -> Valor {
    let capa = |nombre: &str, cuando: Valor, ficheros: Vec<Valor>| {
        objeto([
            ("nombre", Valor::Texto(nombre.to_owned())),
            ("cuando", cuando),
            ("ficheros", Valor::Lista(ficheros)),
        ])
    };
    let base = capa(CAPA_BASE, Valor::Nulo, Vec::new());
    let registradas = capas.iter().map(|c| {
        capa(
            c.nombre.como_texto(),
            Valor::Texto(c.cuando.como_texto().to_owned()),
            c.ficheros
                .como_lista()
                .iter()
                .map(|p| Valor::Texto(p.como_texto().to_owned()))
                .collect(),
        )
    });
    Valor::Lista(std::iter::once(base).chain(registradas).collect())
}

/// Aplica `plan` por la puerta humana y regenera el espejo de preferencias. Dueño único de «aplicar
/// y volcar el fichero» para quien actúa en persona: el método de la tubería y las rutas REST.
///
/// # Errors
///
/// Los de [`aplicar_en_la_base`](crate::almacen::preferencias::aplicar_en_persona).
pub(in crate::demonio) fn aplicar_en_persona(
    estado: &Estado,
    plan: &Plan,
    revision: Option<Revision>,
    origen: Origen,
    resumen: &Resumen,
) -> Result<Aplicado, ErrorAlmacen> {
    let aplicado = estado
        .base
        .con(|a| aplicar_en_la_base(a, plan, revision, origen, resumen))?;
    regenerar_espejo(estado, &aplicado.conjunto);
    Ok(aplicado)
}

/// El origen del texto de `origen`: solo los humanos. `modelo` y `restauracion` no son origen de
/// esta puerta (el modelo tiene la suya, con propuesta).
fn origen_humano(v: Option<&Valor>) -> Result<Origen, ErrorTuberia> {
    match v.and_then(Valor::como_texto) {
        Some("panel") => Ok(Origen::Panel),
        Some("extension") => Ok(Origen::Extension),
        _ => Err(ErrorTuberia::BadRequest(
            "origen debe ser \"panel\" o \"extension\"".to_owned(),
        )),
    }
}

/// La revisión opcional: ausente o `null` es «la vigente»; presente, entero no negativo.
fn revision_opcional(v: Option<&Valor>) -> Result<Option<Revision>, ErrorTuberia> {
    match v {
        None | Some(Valor::Nulo) => Ok(None),
        Some(Valor::Numero(n)) if es_entero_js(*n) && *n >= 0.0 && *n <= 9.0e15 => {
            Revision::nueva(*n as i64)
                .map(Some)
                .map_err(|e| ErrorTuberia::BadRequest(e.mensaje_cliente()))
        }
        Some(_) => Err(ErrorTuberia::BadRequest(
            "revision debe ser un entero no negativo".to_owned(),
        )),
    }
}

/// Un rechazo del almacén como error del protocolo: lo que el plan o la revisión incumplen es del
/// cliente (`bad_request`, para que la interfaz enseñe el mensaje); un fallo del motor o de SQLite
/// es `internal`.
fn traducir(e: ErrorAlmacen) -> ErrorTuberia {
    use crate::error::MotivoPreferencias::Incoherencia;
    match e {
        ErrorAlmacen::Preferencias {
            motivo: Incoherencia { .. },
        } => ErrorTuberia::Internal(e.mensaje_cliente()),
        ErrorAlmacen::Preferencias { .. } => ErrorTuberia::BadRequest(e.mensaje_cliente()),
        otro => ErrorTuberia::Internal(otro.mensaje_cliente()),
    }
}

/// `admin.preferenciasAplicar`: ver la cabecera del módulo.
///
/// # Errors
///
/// [`ErrorTuberia::BadRequest`] si faltan o vienen mal `plan`, `origen`, `revision` o `resumen`, o
/// si el conjunto rechaza el plan (revisión antigua, id inexistente, duplicado, tope de capa...);
/// [`ErrorTuberia::Internal`] si falla el almacén o el motor.
pub fn aplicar(p: &Peticion) -> Resultado {
    let origen = origen_humano(p.params.campo("origen"))?;
    let revision = revision_opcional(p.params.campo("revision"))?;
    let plan = match p.params.campo("plan") {
        Some(v) => Plan::desde_json(v).map_err(traducir)?,
        None => return Err(ErrorTuberia::BadRequest("falta plan".to_owned())),
    };
    let resumen = match p.params.campo("resumen") {
        None | Some(Valor::Nulo) => Resumen::nuevo(&plan.descripcion()),
        Some(Valor::Texto(t)) => Resumen::nuevo(t),
        Some(_) => {
            return Err(ErrorTuberia::BadRequest(
                "resumen debe ser texto".to_owned(),
            ))
        }
    }
    .map_err(traducir)?;
    let aplicado =
        aplicar_en_persona(p.estado, &plan, revision, origen, &resumen).map_err(traducir)?;
    Ok(objeto([(
        "revision",
        Valor::Numero(aplicado.revision.valor() as f64),
    )]))
}
