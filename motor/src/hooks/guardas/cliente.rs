//! Lado del proceso del hook de las guardas: decide si hace falta preguntar al demonio y, si sí,
//! le manda una versión recortada del evento y devuelve su respuesta.
//!
//! Camino real (el mismo que los demás hooks que necesitan la base): proceso del hook, tubería,
//! `hook.event` del demonio. Sin demonio no se arranca ninguno (ver
//! [`super::super::demonio::pedir_hook_sin_arrancar`]) y la herramienta pasa.
//!
//! El evento NO viaja entero: un `Write` trae el contenido completo del fichero y al demonio solo le
//! hace falta quién es el contexto y la ruta (o la capa pedida), así que se le manda eso. Las
//! herramientas que no vigilan las guardas ni siquiera abren la tubería.
//!
//! Puerta pública: [`antes`], [`despues`], [`cierra_peon`].

use super::freno_activo;
use super::herramientas::{clasificar, Clase, Fase};
use crate::hooks::demonio::{con_limite, pedir_hook_sin_arrancar, Desenlace, Peticion};
use crate::hooks::rele::tope_bajo_el_host;
use crate::hooks::{canario, Contexto, Resultado};
use crate::instalador::hooks_claude::timeout_de;
use crate::json::{Objeto, Valor};

/// Nombre del evento del demonio que sirve a las guardas.
pub const EVENTO_DEL_DEMONIO: &str = "guardas";

/// Cliente que declara este adaptador (es el de Claude Code, fijo, como el de los taps).
const CLIENTE: &str = "claude-code";

/// Campos del evento que se reenvían tal cual: identifican el contexto y la herramienta.
const CAMPOS_DE_CONTEXTO: [&str; 4] = ["session_id", "agent_id", "prompt_id", "tool_name"];

/// Recorta `tool_input` a lo que necesita el demonio según el papel de la herramienta. `plan` y
/// `confirmar` viajan como `true`: el demonio solo pregunta si están (un plan puede ser grande y su
/// contenido no interviene en ninguna decisión).
fn entrada_util(clase: Clase, tool_input: Option<&Valor>) -> Option<Valor> {
    let origen = tool_input?.como_objeto()?;
    let mut o = Objeto::new();
    match clase {
        Clase::Escritura(campo) => {
            if let Some(v) = origen.obtener(campo) {
                o.insertar(campo, v.clone());
            }
        }
        Clase::ProponeOConfirma => {
            for campo in ["plan", "confirmar"] {
                if origen.obtener(campo).is_some() {
                    o.insertar(campo, Valor::Booleano(true));
                }
            }
        }
        Clase::CargaCapa => {
            if let Some(v) = origen.obtener("capa") {
                o.insertar("capa", v.clone());
            }
        }
    }
    Some(Valor::Objeto(o))
}

/// Evento recortado para el demonio; `evento` es el nombre del hook que lo manda y manda sobre lo
/// que el cliente hubiera escrito en `hook_event_name`.
fn payload(entrada: &Valor, evento: &str, clase: Option<Clase>) -> Valor {
    let mut o = Objeto::new();
    o.insertar("hook_event_name", Valor::Texto(evento.to_string()));
    for campo in CAMPOS_DE_CONTEXTO {
        if let Some(v) = entrada.campo(campo) {
            o.insertar(campo, v.clone());
        }
    }
    if let Some(entrada_recortada) =
        clase.and_then(|c| entrada_util(c, entrada.campo("tool_input")))
    {
        o.insertar("tool_input", entrada_recortada);
    }
    Valor::Objeto(o)
}

/// Pregunta al demonio y devuelve su salida (vacía = nada que decir). Sin demonio, con el demonio
/// apagado por `ENGRAM_DAEMON=0` o pasado el plazo del hook, devuelve `None` y la herramienta pasa.
fn pedir(
    ctx: &Contexto,
    entrada: &Valor,
    evento: &'static str,
    clase: Option<Clase>,
    guion: &'static str,
) -> Option<String> {
    let enviado = payload(entrada, evento, clase);
    let sesion = entrada.campo("session_id").cloned();
    let ctx2 = ctx.clone();
    let desenlace = con_limite(tope_bajo_el_host(timeout_de(guion)), move || {
        pedir_hook_sin_arrancar(
            &ctx2,
            &Peticion {
                hook: EVENTO_DEL_DEMONIO,
                payload: &enviado,
                sesion: sesion.as_ref(),
                cliente_id: Some(CLIENTE),
                superficie: None,
                ambito: None,
            },
        )
    });
    match desenlace {
        Some(Desenlace::Servido(r)) => r.salida_texto(),
        Some(Desenlace::Desactivado) => None,
        // Sin demonio es el estado normal de quien no lo tiene en marcha, no un fallo: la herramienta
        // pasa y no se deja rastro (un aviso o una línea del canario por cada escritura ensuciaría
        // la salida y los registros de todos los hooks de herramienta).
        Some(Desenlace::Inalcanzable(_)) => None,
        // Un demonio que SÍ existe pero no contesta a tiempo es una anomalía: pasa la herramienta y
        // queda en el registro del canario (si está encendido). El contador de fallos vive en el
        // demonio, que aquí no contesta; nunca stderr, por la misma razón de arriba.
        None => {
            if let Some(ruta) = ctx.registro_canary() {
                canario::registrar(
                    &ruta,
                    "guardas_fallo",
                    vec![
                        ("event", Valor::Texto(evento.to_string())),
                        ("reason", Valor::Texto("timeout".to_string())),
                    ],
                );
            }
            None
        }
    }
}

/// `PreToolUse`: si la herramienta es de las vigiladas, el demonio decide. `Some` = denegar con ese
/// resultado; `None` = seguir con los taps.
pub fn antes(ctx: &Contexto, entrada: &Valor) -> Option<Resultado> {
    let herramienta = entrada.campo("tool_name").and_then(Valor::como_texto)?;
    let clase = clasificar(Fase::Antes, herramienta)?;
    // Interruptor apagado: ni se abre la tubería.
    if !freno_activo(&ctx.config) {
        return None;
    }
    let salida = pedir(
        ctx,
        entrada,
        "PreToolUse",
        Some(clase),
        "hook-pretooluse.js",
    )?;
    (!salida.is_empty()).then(|| Resultado {
        stdout: salida,
        ..Resultado::default()
    })
}

/// `PostToolUse`: anota la carga de una capa. No tiene salida: lo que conteste el demonio no se mira.
pub fn despues(ctx: &Contexto, entrada: &Valor) {
    let Some(herramienta) = entrada.campo("tool_name").and_then(Valor::como_texto) else {
        return;
    };
    let Some(clase) = clasificar(Fase::Despues, herramienta) else {
        return;
    };
    let _ = pedir(
        ctx,
        entrada,
        "PostToolUse",
        Some(clase),
        "hook-posttooluse.js",
    );
}

/// `SubagentStop`: el demonio borra las marcas de ese peón. Sin salida.
pub fn cierra_peon(ctx: &Contexto, entrada: &Valor) {
    let _ = pedir(ctx, entrada, "SubagentStop", None, "hook-subagent-stop.js");
}
