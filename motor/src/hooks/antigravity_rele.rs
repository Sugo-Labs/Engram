//! Cáscaras de Antigravity que hablan con el demonio: `antigravity-session` (`SessionStart`) y
//! `antigravity-pre` (`PreInvocation`). Portan `bin/hook-antigravity-session.js` y
//! `bin/hook-antigravity-pre.js`.
//!
//! Con el demonio como único dueño de la base (D-2) estas cáscaras NO abren la base: lo que Node
//! hacía con `Sessions.lookup` sobre una conexión propia (¿esta conversación ya se sembró? ¿cambió
//! el modelo?) lo decide el evento del demonio ([`crate::demonio::eventos::antigravity`]). Aquí
//! queda lo que solo ve el proceso del hook: su entorno (modelo del selector, fichero de reglas con
//! la semilla), los ficheros temporales (buzón de toques, sello de la trayectoria) y el contrato de
//! salida del cliente (`injectSteps`).
//!
//! Contrato común (heredado de Node): NUNCA bloquean al agente. Cualquier fallo, demonio caído o
//! tope de tiempo da `{}` (o solo lo ya compuesto) con salto final y código 0; la entrada vacía o
//! rota no sale antes, sigue con un evento vacío (la conversación cae a `default`).
//!
//! Puerta pública: [`sesion`], [`pre`].

use super::antigravity::{
    conversacion_del_payload, derivar_superficie, la_abre_un_programa, modelo_del_payload,
    paso_efimero, paso_sistema, respuesta_con_pasos, ruta_buzon_toques, semilla_en_reglas,
    transcript_del_payload, workspace_del_payload, ID_CLIENTE,
};
use super::cerrojo::{leer_sello, ruta_cerrojo, sellar_cerrojo, vaciar_buzon};
use super::demonio::{aviso_inalcanzable, con_limite, pedir_hook, Desenlace, Peticion};
use super::rele::tope_bajo_el_host;
use super::{entrada_vacia, Contexto, Resultado};
use crate::compat_js::a_numero_js;
use crate::compat_js::recortar_js;
use crate::instalador::hooks_antigravity::timeout_antigravity;
use crate::json::{leer, objeto, Valor};
use crate::pendientes::avisos::CAMPO_SIN_PERSONA;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Tope propio de cada cáscara: el timeout que el host cablea para su evento menos el margen común
/// de los hooks (único dueño: `tope_bajo_el_host`), para emitir nosotros y salir limpios en vez de
/// que el host mate el proceso sin salida alguna.
fn limite(evento: &str) -> Duration {
    tope_bajo_el_host(timeout_antigravity(evento))
}

/// Prefijo y clave del sello que guarda cuántos pasos tenía la trayectoria en la última llamada.
const PREFIJO_PASOS: &str = "engram-agy-pasos";

/// Lee el evento tal cual lo haría Node: sin entrada o con una que no es JSON, un objeto vacío.
pub(super) fn evento_o_vacio(crudo: &str) -> Valor {
    if entrada_vacia(crudo) {
        return objeto([]);
    }
    leer(crudo).unwrap_or_else(|_| objeto([]))
}

/// El evento enviado al demonio: el del cliente más lo que solo el proceso del hook puede saber.
///
/// Por qué lo resuelve la cáscara: el demonio tiene otro entorno y otra carpeta de usuario; si
/// dedujera el modelo (`ANTIGRAVITY_MODEL_NAME`) o la semilla del fichero de reglas desde el suyo
/// se equivocaría justo en lo que distingue una máquina de otra. `extra` añade las claves propias
/// de cada cáscara (`engram_recortada`).
fn enriquecido(ctx: &Contexto, evento: &Valor, extra: &[(&str, Valor)]) -> Valor {
    let Valor::Objeto(mut o) = evento.clone() else {
        return evento.clone();
    };
    let entorno = ctx.config.texto("ANTIGRAVITY_MODEL_NAME");
    if let Some(modelo) = modelo_del_payload(evento, entorno) {
        o.insertar("modelName", Valor::Texto(modelo));
    }
    // Con la semilla en el fichero de reglas, los reflejos ya los carga el host: empujarlos otra
    // vez los duplicaría en toda la conversación.
    o.insertar(
        "engram_incluir_reflejos",
        Valor::Booleano(!semilla_en_reglas(evento, &ctx.config)),
    );
    for (clave, valor) in extra {
        o.insertar(*clave, valor.clone());
    }
    Valor::Objeto(o)
}

/// Pide `hook` al demonio y devuelve su texto (vacío si no hay nada o no se pudo servir; en ese
/// caso deja el aviso en `avisos`, que es lo único que distingue «sin nada» de «sin demonio»).
pub(super) fn pedir(
    ctx: &Contexto,
    hook: &str,
    payload: &Valor,
    conversacion: &str,
    superficie: Option<&str>,
    avisos: &mut Vec<String>,
) -> String {
    let sesion = Valor::Texto(conversacion.to_string());
    let peticion = Peticion {
        hook,
        payload,
        sesion: Some(&sesion),
        cliente_id: Some(ID_CLIENTE),
        superficie,
        ambito: None,
    };
    match pedir_hook(ctx, &peticion) {
        Desenlace::Desactivado => String::new(),
        Desenlace::Inalcanzable(codigo) => {
            avisos.push(aviso_inalcanzable(hook, &codigo));
            String::new()
        }
        Desenlace::Servido(r) => r.salida_texto().unwrap_or_default(),
    }
}

/// Añade los avisos acumulados a stderr del resultado.
fn con_avisos(mut r: Resultado, avisos: &[String]) -> Resultado {
    for a in avisos {
        r = r.con_aviso(a);
    }
    r
}

/// `antigravity-session`: siembra el arranque UNA vez por conversación (el evento del demonio
/// deduplica contra la base). El mensaje es de sistema: persiste en la trayectoria y se paga una
/// sola vez, a diferencia del efímero, que obligaría a repetirlo en cada turno.
pub fn sesion(ctx: &mut Contexto, crudo: &str) -> Resultado {
    let ctx = ctx.clone();
    let crudo = crudo.to_string();
    con_limite(limite("SessionStart"), move || servir_sesion(&ctx, &crudo)).unwrap_or_else(|| {
        Resultado::vacio()
            .con_salto()
            .con_aviso("[antigravity-session hook] timeout")
    })
}

fn servir_sesion(ctx: &Contexto, crudo: &str) -> Resultado {
    let evento = evento_o_vacio(crudo);
    let conversacion = conversacion_del_payload(&evento, &ctx.config);
    let superficie = derivar_superficie(&evento);
    let enviado = enriquecido(ctx, &evento, &[]);
    let mut avisos = Vec::new();
    let texto = pedir(
        ctx,
        "antigravity-session",
        &enviado,
        &conversacion,
        superficie.as_deref(),
        &mut avisos,
    );
    con_avisos(respuesta_con_pasos(vec![paso_sistema(&texto)]), &avisos)
}

/// `antigravity-pre`: primera llamada del turno. Re-siembra el arranque si toca, anota el cambio de
/// modelo y añade el bloque de memoria del turno (efímero: se descarta al acabar el turno).
///
/// Solo la invocación 0 hace trabajo; las siguientes (tras cada herramienta) solo entregan los
/// toques que el hook de herramienta dejó en el buzón. Si se agota el tiempo se emite lo que ya
/// estuviera compuesto del arranque: perderlo obligaría a repetirlo el turno siguiente.
pub fn pre(ctx: &mut Contexto, crudo: &str) -> Resultado {
    let ctx = ctx.clone();
    let crudo = crudo.to_string();
    // El arranque compuesto antes de agotar el tiempo (la respuesta ya serializada).
    let a_salvo: Arc<Mutex<Option<Resultado>>> = Arc::new(Mutex::new(None));
    let compartido = Arc::clone(&a_salvo);
    con_limite(limite("PreInvocation"), move || {
        servir_pre(&ctx, &crudo, &compartido)
    })
    .unwrap_or_else(|| {
        let guardado = a_salvo.lock().ok().and_then(|g| g.clone());
        guardado
            .unwrap_or_else(|| Resultado::vacio().con_salto())
            .con_aviso("[antigravity-pre hook] timeout")
    })
}

fn servir_pre(ctx: &Contexto, crudo: &str, a_salvo: &Mutex<Option<Resultado>>) -> Resultado {
    let evento = evento_o_vacio(crudo);
    let conversacion = conversacion_del_payload(&evento, &ctx.config);
    let buzon = ruta_buzon_toques(&conversacion, &ctx.carpeta_de_cerrojos());

    // `Number(x) || 0`: ausente o no numérico cuenta como 0.
    let invocacion = evento.campo("invocationNum").map_or(0.0, a_numero_js);
    if invocacion != 0.0 && !invocacion.is_nan() {
        return respuesta_con_pasos(vec![paso_efimero(&vaciar_buzon(&buzon))]);
    }

    // Los toques de la invocación anterior ya no valen para el turno nuevo.
    vaciar_buzon(&buzon);
    let mut ctx = ctx.clone();
    ctx.cargar_env();
    let ctx = &ctx;

    let mut avisos = Vec::new();
    let superficie = derivar_superficie(&evento);
    let recortada = trayectoria_recortada(
        ctx,
        &conversacion,
        evento.campo("initialNumSteps").map(a_numero_js),
    );
    let enviado = enriquecido(
        ctx,
        &evento,
        &[("engram_recortada", Valor::Booleano(recortada))],
    );
    let arranque = paso_sistema(&pedir(
        ctx,
        "antigravity-pre",
        &enviado,
        &conversacion,
        superficie.as_deref(),
        &mut avisos,
    ));
    if arranque.is_some() {
        if let Ok(mut g) = a_salvo.lock() {
            *g = Some(respuesta_con_pasos(vec![arranque.clone()]));
        }
    }

    let turno = paso_efimero(&bloque_de_turno(
        ctx,
        &evento,
        &conversacion,
        superficie.as_deref(),
        &mut avisos,
    ));
    con_avisos(respuesta_con_pasos(vec![arranque, turno]), &avisos)
}

/// Último mensaje del usuario que trae el payload (el contrato no fija el nombre del campo).
fn ultimo_prompt_del_usuario(evento: &Valor) -> &str {
    ["lastUserInput", "userMessage", "prompt"]
        .iter()
        .filter_map(|c| evento.campo(c).and_then(Valor::como_texto))
        .find(|t| !recortar_js(t).is_empty())
        .unwrap_or("")
}

/// Bloque de memoria del turno: el mismo evento `user-prompt` que sirve a Claude Code, con el
/// perfil de Antigravity. Vacío si no hay mensaje; si es corto, lo decide el demonio.
fn bloque_de_turno(
    ctx: &Contexto,
    evento: &Valor,
    conversacion: &str,
    superficie: Option<&str>,
    avisos: &mut Vec<String>,
) -> String {
    let prompt = ultimo_prompt_del_usuario(evento);
    if prompt.is_empty() {
        return String::new();
    }
    let mut campos = vec![
        ("prompt", Valor::Texto(prompt.to_string())),
        ("session_id", Valor::Texto(conversacion.to_string())),
    ];
    // Las claves ausentes no viajan (en JS un `undefined` desaparece al serializar).
    if let Some(cwd) = workspace_del_payload(evento) {
        campos.push(("cwd", Valor::Texto(cwd)));
    }
    if let Some(ruta) = transcript_del_payload(evento) {
        campos.push(("transcript_path", Valor::Texto(ruta.to_string())));
    }
    if la_abre_un_programa(evento) {
        campos.push((CAMPO_SIN_PERSONA, Valor::Booleano(true)));
    }
    let mut payload = objeto([]);
    if let Valor::Objeto(o) = &mut payload {
        for (clave, valor) in campos {
            o.insertar(clave, valor);
        }
    }
    pedir(
        ctx,
        "user-prompt",
        &payload,
        conversacion,
        superficie,
        avisos,
    )
}

/// ¿Se recortó la trayectoria desde la última llamada (el host la resumió)? Compara los pasos de
/// ahora con los sellados la vez anterior y SELLA los de ahora. Sin dato numérico positivo no hay
/// señal (y no se sella): un evento sin el contador no debe borrar el último valor bueno.
///
/// Por qué un fichero y no la base: es estado del proceso del hook, no de la sesión, y la base es
/// del demonio.
fn trayectoria_recortada(ctx: &Contexto, conversacion: &str, pasos: Option<f64>) -> bool {
    let Some(actual) = pasos.filter(|p| p.is_finite() && *p > 0.0) else {
        return false;
    };
    let ruta = ruta_cerrojo(
        &format!("antigravity-pasos:{conversacion}"),
        PREFIJO_PASOS,
        &ctx.carpeta_de_cerrojos(),
    );
    let previo = leer_sello(&ruta);
    // Los pasos caben de sobra en un i64; el sello se escribe como entero decimal.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "el contador de pasos es un entero pequeño que JSON entrega como f64"
    )]
    sellar_cerrojo(&ruta, actual as i64);
    previo.is_some_and(|p| actual < p)
}
