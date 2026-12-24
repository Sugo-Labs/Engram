//! `oido.registrar`: alta de un oído y paso de la conexión a PASIVA.
//!
//! El scope VIAJA por el canal (`client_scope`, como en `tool.call`), no se deduce aquí: el proceso
//! del oído lo calcula con el mismo núcleo que el cliente usa para el `project_scope` de las
//! pendientes, así el toque casa con ellas por construcción. Deducirlo en el demonio desde un `cwd`
//! discreparía (su `cwd` es su instalación, no el workspace).
//!
//! La conexión pasa a pasiva SOLO si el oído quedó registrado: un duplicado termina enseguida y,
//! mientras vive, se comporta como un cliente normal. Si era el único cliente, la entrada de la
//! conexión canceló la descarga de modelos y ahora procede rearmarla (un oído no va a pedir nada).
//! Tras el alta se pide disparar el reloj de toques una vez enviada la respuesta.
//!
//! Puerta pública: [`registrar`].

use super::texto_recortado;
use crate::almacen::nombres_proyecto::nombre_vigente;
use crate::demonio::oidos::EstadoAlta;
use crate::demonio::reparto::{Peticion, Resultado};
use crate::error::ErrorTuberia;
use crate::json::{objeto, Valor};

/// `oido.registrar`: `{estado: "registrado" | "duplicado", scope}`.
///
/// # Errors
///
/// [`ErrorTuberia::BadRequest`] si falta `params.session_id`; [`ErrorTuberia::Internal`] si no se
/// pueden leer las uniones de nombres.
pub fn registrar(p: &Peticion) -> Resultado {
    let dado = texto_recortado(p.params.campo("client_scope"));
    let session_id = sesion_de(p)?;
    // Los avisos programados llevan el nombre vigente: el oído tiene que casar con él.
    let scope = p
        .estado
        .base
        .con(|a| a.leer(|l| nombre_vigente(l, dado.as_deref())))
        .map_err(|e| ErrorTuberia::Internal(e.mensaje_cliente()))?;
    let estado = p.estado.oidos.registrar(
        session_id,
        scope.clone(),
        p.conexion_id,
        std::sync::Arc::clone(p.conexion),
    );
    if estado == EstadoAlta::Registrado {
        p.estado.conexiones.marcar_pasiva(p.conexion_id);
        if p.estado.conexiones.activas() == 0 {
            p.estado.armar_descarga(None);
        }
        // Un oído que llega DESPUÉS del vencimiento recibe lo que le tocaba (`alAlta` de Node).
        p.pedir_toques();
    }
    Ok(objeto([
        (
            "estado",
            Valor::Texto(
                match estado {
                    EstadoAlta::Registrado => "registrado",
                    EstadoAlta::Duplicado => "duplicado",
                }
                .to_string(),
            ),
        ),
        ("scope", scope.map_or(Valor::Nulo, Valor::Texto)),
    ]))
}

/// `params.session_id` como texto no vacío: la misma validación para el alta y la despedida (un
/// oído se identifica igual al entrar que al salir).
fn sesion_de<'a>(p: &Peticion<'a>) -> Result<&'a str, ErrorTuberia> {
    match p.params.campo("session_id") {
        Some(Valor::Texto(s)) if !s.is_empty() => Ok(s),
        _ => Err(ErrorTuberia::BadRequest(
            "falta params.session_id".to_string(),
        )),
    }
}

/// `oido.despedir`: `{despedido: bool}`. Despide al oído de `params.session_id` (y lo da de baja);
/// `false` si esa sesión no tenía oído o su conexión ya no admitía escritura.
///
/// # Errors
///
/// [`ErrorTuberia::BadRequest`] si falta `params.session_id`.
pub fn despedir(p: &Peticion) -> Resultado {
    let session_id = sesion_de(p)?;
    let oidos = &p.estado.oidos;
    let despedido = oidos
        .de_sesion(session_id)
        .is_some_and(|oido| oidos.despedir(&oido, p.estado.opciones.limites.tiempo_escritura));
    Ok(objeto([("despedido", Valor::Booleano(despedido))]))
}
