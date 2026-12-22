//! `PostModelSwitch` (`runPostModelSwitchHook`): anota en la tabla de sesiones el modelo al que la
//! sesión acaba de cambiar. Es observacional: no inyecta contexto, no embebe y un fallo del almacén
//! se anota sin interrumpir el cambio de modelo del usuario.
//!
//! Por qué hace falta: el único evento que traía el modelo era el inicio de sesión (y la propia
//! documentación del cliente advierte que no siempre lo incluye). Con el modelo a NULL la higiene
//! no deduce la ventana de contexto y avisa con el umbral equivocado. `PostModelSwitch` lo trae
//! siempre y también dispara al restaurar el modelo al reanudar, que cubre justo el hueco. La
//! clave de la fila es el `session_id` del payload, la misma de los demás eventos.
//!
//! El `client_id` es el DECLARADO por el adaptador (nunca deducido): sin él, `claude-code`, el
//! único cliente que emite el evento de forma nativa.
//!
//! Puerta pública: [`post_model_switch`].

use super::{EntornoEvento, Entrada};
use crate::almacen::sesiones::fijar_modelo;
use crate::compat_js::{a_cadena_js, es_verdadero_js, iso_desde_ms, recortar_js};
use crate::herramientas::contexto::Base;
use crate::hooks::canario::anexar;
use crate::json::{Objeto, Valor};

/// Anota el cambio de modelo. Devuelve el texto del hook (siempre vacío).
pub fn post_model_switch<B: Base>(e: &EntornoEvento<'_, B>, entrada: &Entrada<'_>) -> String {
    // Interruptor estricto: solo `1` lo apaga.
    if e.config.texto("ENGRAM_MODEL_SWITCH_HOOK_DISABLE") == Some("1") {
        return String::new();
    }
    let destino = match entrada.campo("to_model") {
        Some(Valor::Texto(t)) => recortar_js(t),
        _ => "",
    };
    let sesion = entrada
        .campo("session_id")
        .filter(|v| es_verdadero_js(v))
        .or(entrada.session_id.filter(|v| es_verdadero_js(v)))
        .map(a_cadena_js);
    let (false, Some(sesion)) = (destino.is_empty(), sesion) else {
        return String::new();
    };
    let cliente = recortar_js(entrada.client_id.unwrap_or(""));
    let cliente = if cliente.is_empty() {
        "claude-code"
    } else {
        cliente
    };
    match e.base.con(|a| {
        a.escribir(|t| {
            fijar_modelo(
                t,
                Some(cliente),
                Some(&sesion),
                Some(destino),
                None,
                e.ahora,
            )
        })
    }) {
        Ok(r) => {
            // Con esto se reconstruye después con qué modelo se trabajó cada tramo de una sesión.
            if let Some(ruta) = e.hooks.registro_canary() {
                let mut l = Objeto::new();
                l.insertar("ts", Valor::Texto(iso_desde_ms(e.ahora)));
                l.insertar("type", Valor::Texto("model_switch".to_string()));
                l.insertar("session_id", Valor::Texto(sesion));
                l.insertar(
                    "from_model",
                    match entrada.campo("from_model") {
                        Some(Valor::Texto(t)) => Valor::Texto(t.clone()),
                        _ => Valor::Nulo,
                    },
                );
                l.insertar("to_model", Valor::Texto(destino.to_string()));
                l.insertar("created", Valor::Booleano(r.created));
                l.insertar("updated", Valor::Booleano(r.updated));
                let _ = anexar(&ruta, l);
            }
        }
        Err(x) => e.avisar(format!(
            "[engram hook] PostModelSwitch omitido: {}",
            x.mensaje_cliente()
        )),
    }
    String::new()
}
