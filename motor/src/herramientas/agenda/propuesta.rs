//! `set_preference`: la ÚNICA puerta de escritura de preferencias del modelo (spec §7.2).
//!
//! Dos pasos, porque guardar no es añadir una línea sino cambiar las reglas del usuario y él tiene
//! que ver el resultado antes de que exista:
//!
//! 1. **Proponer** (`plan` + `revision`): el motor comprueba que la revisión sea la vigente y que la
//!    sesión haya repasado todas las capas, valida y simula el plan SIN aplicarlo, guarda la
//!    propuesta y devuelve el «antes y después» compuesto por el motor (no por el modelo), un token
//!    y la orden de enseñarlo literal y esperar.
//! 2. **Confirmar** (`confirmar`): aplica la propuesta si sigue viva y su revisión sigue siendo la
//!    vigente, y deja el conjunto resultante en [`Efectos::espejo`] para que quien llama regenere
//!    el fichero espejo con el mecanismo de siempre.
//!
//! Esta herramienta es un ADAPTADOR fino: la validación, la simulación, las cuentas, la propuesta y
//! la aplicación son de [`crate::almacen::preferencias`]; el texto, de
//! [`crate::formato::preferencias`]. La llamada antigua `{trigger, lesson}` no escribe nada y
//! devuelve el procedimiento, para que un modelo que la recuerde de otra versión aprenda el camino
//! nuevo en vez de fallar a ciegas. «Proponer y confirmar en el mismo turno» lo impide la guarda de
//! turno de los hooks, que ve el turno; aquí no se conoce.
//!
//! Puerta pública: [`set_preference`].

use super::super::contexto::{Base, Contexto};
use super::super::respuesta::Respuesta;
use crate::almacen::preferencias::propuestas::{confirmar, proponer, VIGENCIA_MS};
use crate::almacen::preferencias::{Plan, Resumen, Revision, TOPE_DE_CAPA};
use crate::compat_js::es_entero_js;
use crate::error::{ErrorAlmacen, MotivoPreferencias};
use crate::formato::preferencias::render_antes_y_despues;
use crate::json::Valor;
use crate::recursos::instrucciones_de_repaso;

/// `v` si el parámetro viene con algún valor (`null` cuenta como ausente).
fn presente(v: Option<&Valor>) -> Option<&Valor> {
    v.filter(|v| !matches!(v, Valor::Nulo))
}

/// La revisión del parámetro `revision`: entero no negativo.
fn revision_de(v: Option<&Valor>) -> Result<Revision, String> {
    match presente(v) {
        None => Err(
            "falta `revision`: la que te dio get_preferences(capa: \"<nombre>\", repaso: true)"
                .to_owned(),
        ),
        Some(Valor::Numero(n)) if es_entero_js(*n) && *n >= 0.0 && *n <= 9.0e15 => {
            Revision::nueva(*n as i64).map_err(|e| e.mensaje_cliente())
        }
        Some(_) => Err("`revision` debe ser un entero no negativo".to_owned()),
    }
}

/// El resumen que llevará la revisión: el del modelo si lo manda, o la descripción del plan.
fn resumen_de(v: Option<&Valor>, plan: &Plan) -> Result<Resumen, String> {
    match presente(v) {
        None => Resumen::nuevo(&plan.descripcion()).map_err(|e| e.mensaje_cliente()),
        Some(Valor::Texto(t)) => Resumen::nuevo(t).map_err(|e| e.mensaje_cliente()),
        Some(_) => Err("`resumen` debe ser texto".to_owned()),
    }
}

/// Lo que devuelve la llamada antigua `{trigger, lesson}` (y la que no trae ni `plan` ni
/// `confirmar`): nada se ha escrito, y el procedimiento completo.
fn procedimiento() -> String {
    format!(
        "set_preference: no se ha guardado nada. Esta herramienta ya no guarda una preferencia \
         suelta (`trigger` y `lesson`): guardar es proponer un cambio sobre el conjunto entero y \
         esperar el sí del usuario.\n\n\
         Llama a set_preference con `plan` y `revision` para PROPONER, y con `confirmar` (el token \
         que te devuelva) para APLICAR.\n\n{}",
        instrucciones_de_repaso().trim_end()
    )
}

/// `set_preference`: ver la cabecera del módulo.
pub fn set_preference<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    match (
        presente(args.campo("plan")),
        presente(args.campo("confirmar")),
    ) {
        (None, None) => Respuesta::Error(procedimiento()),
        (Some(_), Some(_)) => Respuesta::Error(
            "set_preference: pasa `plan` (para proponer) o `confirmar` (para aplicar), no los dos"
                .to_owned(),
        ),
        (Some(plan), None) => proponer_plan(cx, args, plan),
        (None, Some(token)) => confirmar_propuesta(cx, token),
    }
}

/// Paso 1: proponer.
fn proponer_plan<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor, plan: &Valor) -> Respuesta {
    let fallo = |m: String| Respuesta::Error(format!("set_preference: {m}"));
    let plan = match Plan::desde_json(plan) {
        Ok(p) => p,
        Err(e) => return fallo(e.mensaje_cliente()),
    };
    let revision = match revision_de(args.campo("revision")) {
        Ok(r) => r,
        Err(m) => return fallo(m),
    };
    let resumen = match resumen_de(args.campo("resumen"), &plan) {
        Ok(r) => r,
        Err(m) => return fallo(m),
    };
    let sesion = cx.preferencias;
    let hecho = cx.base.con(|a| {
        a.escribir(|t| {
            let propuesto = proponer(t, sesion.identificador(), revision, &plan, &resumen, |c| {
                sesion.exigir_repaso(c)
            })?;
            let mostrado = render_antes_y_despues(&propuesto.antes, &propuesto.simulacion);
            // Un «antes y después» que no cabe entero no se puede leer entero antes de confirmar:
            // se rechaza y, al deshacerse la transacción, no queda propuesta.
            let medida = mostrado.chars().count();
            if medida > TOPE_DE_CAPA {
                return Err(ErrorAlmacen::Preferencias {
                    motivo: MotivoPreferencias::PropuestaDemasiadoGrande {
                        medida,
                        tope: TOPE_DE_CAPA,
                    },
                });
            }
            Ok((propuesto.propuesta.token, mostrado))
        })
    });
    match hecho {
        Ok((token, mostrado)) => Respuesta::Texto(respuesta_de_propuesta(&token, &mostrado)),
        Err(e) => fallo(e.mensaje_cliente()),
    }
}

/// El texto de una propuesta aceptada: lo que hay que enseñar, el token y la orden de esperar.
/// Está aquí y no en el render porque es la orden al modelo de ESTA herramienta, no un formato del
/// conjunto.
fn respuesta_de_propuesta(token: &str, mostrado: &str) -> String {
    let horas = VIGENCIA_MS / (60 * 60 * 1000);
    format!(
        "📝 PROPUESTA registrada. NO se ha aplicado nada todavía.\n\n\
         {mostrado}\n\
         Token de confirmación: {token}\n\n\
         INSTRUCCIÓN: enséñale al usuario el «antes y después» de arriba TAL CUAL, sin \
         resumirlo, y ESPERA su respuesta en otro turno. Solo si dice que sí, llama a \
         set_preference con {{\"confirmar\": \"{token}\"}}. La propuesta caduca a las {horas} h y \
         otra propuesta de esta sesión la sustituye."
    )
}

/// Paso 2: confirmar.
fn confirmar_propuesta<B: Base>(cx: &mut Contexto<'_, B>, token: &Valor) -> Respuesta {
    let fallo = |m: String| Respuesta::Error(format!("set_preference: {m}"));
    let Valor::Texto(token) = token else {
        return fallo("`confirmar` debe ser el token (texto) que devolvió la propuesta".to_owned());
    };
    match cx.base.con(|a| a.escribir(|t| confirmar(t, token.trim()))) {
        Ok(aplicado) => {
            let revision = aplicado.revision;
            cx.efectos.espejo = Some(aplicado.conjunto);
            Respuesta::Texto(format!(
                "✅ Cambio aplicado: las preferencias están ahora en la revisión {revision}."
            ))
        }
        Err(e) => fallo(e.mensaje_cliente()),
    }
}
