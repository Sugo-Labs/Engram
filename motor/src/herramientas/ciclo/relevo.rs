//! `supersede` y `unsupersede` (`handleSupersede` y `handleUnsupersede` de Node).
//!
//! Carril AUTOMÁTICO del supersede (higiene de estado del motor al publicar): `origin` que empiece
//! por `auto` solo se concede con el interruptor encendido, verdad terreno en `reason` (longitud
//! mínima recortada) y presupuesto en la sesión (tope anti-cascada). Cualquier fallo lo RECHAZA con
//! su motivo (nunca degrada a aplicar a ciegas). El presupuesto se reserva de forma atómica antes
//! de escribir y se devuelve si la escritura falla: es el mismo efecto que el «sumar tras el éxito»
//! de Node sin la carrera entre dos llamadas de la misma sesión.
//!
//! `unsupersede` solo revierte relevos automáticos (asimetría deliberada: uno firmado por una
//! persona no se deshace sin ella); la regla vive en el almacén.
//!
//! Puerta pública: [`supersede`], [`unsupersede`].

use super::super::argumentos::{debe_ser_texto, id_js, IdJs};
use super::super::contexto::{Base, Contexto};
use super::super::respuesta::Respuesta;
use crate::almacen::ciclo::{deshacer_supersesion, superseder};
use crate::compat_js::{iso_desde_ms, longitud_utf16, recortar_js};
use crate::formato::ciclo::{
    auto_tope, desupersedida, linea_auto_supersede, no_desupersedida, sustituida,
    AUTO_DESHABILITADO, AUTO_SIN_VERDAD,
};
use crate::json::{objeto, Valor};

/// Origen que se graba en el carril automático.
const ORIGEN_AUTO: &str = "auto-ship";
/// Origen por defecto.
const ORIGEN_MANUAL: &str = "manual";

/// El id de un parámetro como `Number` para el almacén, o el error de Node si no es un entero ≥ 1.
fn id_o_error(args: &Valor, campo: &str, herramienta: &str) -> Result<f64, Respuesta> {
    match id_js(args.campo(campo)) {
        IdJs::NoEntero => Err(Respuesta::Error(format!(
            "{herramienta}: el parámetro `{campo}` debe ser entero positivo."
        ))),
        // El almacén valida otra vez y decide su propio mensaje (como `Lifecycle` en Node).
        IdJs::Inexistente(x) => Ok(x),
        IdJs::Valido(id) => Ok(id.valor() as f64),
    }
}

/// `supersede`. Nunca lanza.
pub fn supersede<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let viejo = match id_o_error(args, "old_id", "supersede") {
        Ok(v) => v,
        Err(r) => return r,
    };
    let nuevo = match id_o_error(args, "new_id", "supersede") {
        Ok(v) => v,
        Err(r) => return r,
    };
    // DH-1 para un `reason` que no es texto, pero DESPUÉS de las comprobaciones del carril
    // automático, que en Node lo veían como «sin verdad terreno».
    let motivo = match args.campo("reason") {
        None | Some(Valor::Nulo) => Ok(None),
        Some(Valor::Texto(t)) => Ok(Some(t.clone())),
        Some(_) => Err(()),
    };
    let quiere_auto =
        matches!(args.campo("origin"), Some(Valor::Texto(o)) if o.starts_with("auto"));
    let mut origen = ORIGEN_MANUAL;
    if quiere_auto {
        if !cx.entorno.auto_supersede {
            return Respuesta::Error(AUTO_DESHABILITADO.to_string());
        }
        let (maximo, verdad_minima) = cx.presupuesto.limites();
        let verdad = match &motivo {
            Ok(Some(m)) => longitud_utf16(recortar_js(m)),
            _ => 0,
        };
        if verdad < verdad_minima as usize {
            return Respuesta::Error(AUTO_SIN_VERDAD.to_string());
        }
        if !cx.presupuesto.reservar() {
            return Respuesta::Error(auto_tope(maximo));
        }
        origen = ORIGEN_AUTO;
    }
    let Ok(motivo) = motivo else {
        if quiere_auto {
            cx.presupuesto.devolver();
        }
        return Respuesta::Error(format!("supersede: {}", debe_ser_texto("reason")));
    };
    let hecho = cx
        .base
        .con(|a| a.escribir(|t| superseder(t, viejo, nuevo, motivo.as_deref(), origen)));
    let r = match hecho {
        Ok(r) => r,
        Err(e) => {
            if quiere_auto {
                cx.presupuesto.devolver();
            }
            // Node devolvía el mensaje del ciclo de vida tal cual, sin prefijo.
            return Respuesta::Error(e.mensaje_cliente());
        }
    };
    let auto = r.origen == ORIGEN_AUTO;
    if auto {
        cx.efectos.registro.push(linea_auto_supersede(
            r.id_vieja,
            r.id_nueva,
            r.motivo.as_deref().unwrap_or("null"),
        ));
    }
    Respuesta::Json(objeto([
        ("ok", Valor::Booleano(true)),
        ("old_id", r.id_vieja.a_json()),
        ("new_id", r.id_nueva.a_json()),
        ("superseded_at", Valor::Numero(r.superseded_at as f64)),
        (
            "superseded_at_iso",
            Valor::Texto(iso_desde_ms(r.superseded_at)),
        ),
        ("reason", r.motivo.clone().map_or(Valor::Nulo, Valor::Texto)),
        ("origin", Valor::Texto(r.origen.clone())),
        (
            "message",
            Valor::Texto(sustituida(r.id_vieja, r.id_nueva, auto)),
        ),
    ]))
}

/// `unsupersede`. Nunca lanza.
pub fn unsupersede<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let viejo = match id_o_error(args, "old_id", "unsupersede") {
        Ok(v) => v,
        Err(r) => return r,
    };
    let r = match cx
        .base
        .con(|a| a.escribir(|t| deshacer_supersesion(t, viejo)))
    {
        Ok(r) => r,
        Err(e) => return Respuesta::Error(e.mensaje_cliente()),
    };
    let mensaje = if r.revertida {
        desupersedida(r.id_viejo, r.era_supersedida_por)
    } else {
        no_desupersedida(r.id_viejo, &r.motivo)
    };
    Respuesta::Json(objeto([
        ("ok", Valor::Booleano(r.revertida)),
        ("old_id", r.id_viejo.a_json()),
        (
            "was_superseded_by",
            r.era_supersedida_por.map_or(Valor::Nulo, |i| i.a_json()),
        ),
        ("reason", Valor::Texto(r.motivo.clone())),
        ("message", Valor::Texto(mensaje)),
    ]))
}
