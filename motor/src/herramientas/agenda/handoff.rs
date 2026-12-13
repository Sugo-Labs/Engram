//! `handoff`: la capa efímera (`handleHandoff` de Node y la clase `Handoff` de `src/handoff.js`).
//!
//! El estado de un trabajo a medias que sobrevive a un cierre de sesión o a `/compact` y muere al
//! retomarlo. HUECO ÚNICO por proyecto (el último `set` pisa), con plazo blando: un handoff más
//! viejo que [`super::super::EntornoHerramientas::ttl_handoff_ms`] cuenta como inexistente al
//! leerlo (el barrido físico lo hace el cierre del demonio). La persistencia y el casado por clave
//! son del almacén ([`crate::almacen::pendientes::handoff`]); el texto, de
//! [`crate::formato::agenda`].
//!
//! Si `get` no encuentra el hueco, en vez de negar en seco lista los handoffs vivos: el ámbito de la
//! sesión puede no ser el que guardó el estado (otro espacio de trabajo, otra caja del nombre) y el
//! agente necesita saber que existen para repetir `get` con el suyo.
//!
//! Argumentos de otro tipo, como en Node: un `resumen` que no es texto llega vacío al almacén y da
//! su mensaje; un `detalle` que no es texto se ignora (se reutiliza el resumen).
//!
//! Puerta pública: [`handoff`].

use super::super::contexto::{Base, Contexto};
use super::super::respuesta::Respuesta;
use crate::almacen::pendientes::handoff::{
    guardar_handoff, leer_handoff, limpiar_handoff, listar_handoffs,
};
use crate::compat_js::{a_cadena_js, es_verdadero_js};
use crate::formato::agenda::{indice_de_handoffs, render_handoff};
use crate::json::Valor;

/// `handoff`. Nunca lanza.
pub fn handoff<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let op = args.campo("op");
    let scope = cx.ambito.scope_de_llamada(args.campo("project_scope"), || {
        cx.entorno.ambito_local.clone()
    });
    let nombre = scope.as_deref().unwrap_or("(sin proyecto)");
    let fallo = |op: &str, m: String| Respuesta::Error(format!("handoff {op}: {m}"));
    match op.and_then(Valor::como_texto) {
        Some("set") => {
            let resumen = match args.campo("resumen") {
                Some(v) if es_verdadero_js(v) => v.como_texto().unwrap_or(""),
                _ => return Respuesta::Error("handoff set: `resumen` es obligatorio".to_string()),
            };
            let detalle = args.campo("detalle").and_then(Valor::como_texto);
            match cx
                .base
                .con(|a| a.escribir(|t| guardar_handoff(t, resumen, detalle, scope.as_deref())))
            {
                Ok(r) => {
                    let verbo = if r.creada {
                        "guardado"
                    } else {
                        "actualizado (pisó el anterior)"
                    };
                    Respuesta::Texto(format!(
                        "🔄 Handoff {verbo} para «{nombre}».\n\n🎯 {resumen}"
                    ))
                }
                Err(e) => fallo("set", e.mensaje_cliente()),
            }
        }
        Some("get") => {
            let (ahora, ttl) = (cx.ahora, cx.entorno.ttl_handoff_ms);
            // `now - updated_at > ttl`: caducado, como si no existiera.
            let vivo = |actualizado: i64| ahora.saturating_sub(actualizado) as f64 <= ttl;
            let leido = cx.base.con(|a| {
                a.leer(|l| {
                    let propio = leer_handoff(l, scope.as_deref())?.filter(|h| vivo(h.updated_at));
                    if propio.is_some() {
                        return Ok((propio, Vec::new()));
                    }
                    let vivos = listar_handoffs(l, true)?
                        .into_iter()
                        .filter(|h| vivo(h.updated_at))
                        .collect();
                    Ok((None, vivos))
                })
            });
            match leido {
                Ok((Some(h), _)) => Respuesta::Texto(render_handoff(&h)),
                Ok((None, vivos)) => {
                    let mut texto = format!("🔄 No hay handoff activo para «{nombre}».");
                    if !vivos.is_empty() {
                        texto.push_str(&format!(
                            "\n\n🗂 Handoffs vivos (más reciente primero):\n{}\n\n*si buscas uno de estos, repite `handoff get` con su `project_scope`*",
                            indice_de_handoffs(&vivos)
                        ));
                    }
                    Respuesta::Texto(texto)
                }
                Err(e) => fallo("get", e.mensaje_cliente()),
            }
        }
        Some("clear") => {
            match cx
                .base
                .con(|a| a.escribir(|t| limpiar_handoff(t, scope.as_deref())))
            {
                Ok(r) => Respuesta::Texto(match (r.limpiado, r.id) {
                    (true, Some(id)) => format!("✅ Handoff #{id} borrado (trabajo retomado)."),
                    _ => format!("🔄 No había handoff que borrar para «{nombre}»."),
                }),
                Err(e) => fallo("clear", e.mensaje_cliente()),
            }
        }
        _ => Respuesta::Error(format!(
            "handoff: op desconocida «{}» (usa set|get|clear)",
            op.map_or_else(|| "undefined".to_string(), a_cadena_js)
        )),
    }
}
