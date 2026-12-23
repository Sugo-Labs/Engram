//! Hooks «relé» hacia el demonio: `UserPromptSubmit`, `SubagentStart`, `PostModelSwitch` y
//! `SessionStart`.
//!
//! Los tres hacen lo mismo con matices de contrato: leen el evento de Claude Code, se lo
//! reenvían ENTERO al demonio (`hook.event`) y emiten lo que éste devuelva (o `{}` en el
//! observacional). La lógica de negocio (recall, preferencias, anotar el modelo de la sesión)
//! corre DENTRO del demonio; aquí solo se adapta la entrada y la salida. Una única
//! implementación parametrizada por `Perfil` evita tres copias que divergirían justo en lo
//! que el cliente ve: qué sale por stdout, por stderr y con qué código.
//!
//! Decisiones del traspaso (D-2, D-3, D-5): sin demonio, con `ENGRAM_DAEMON=0` o con el
//! demonio caído el hook calla y sale con 0 (en `postmodelswitch` con `{}`); no existe el modo
//! directo de Node; y donde Node escribía un texto de V8 (`null` en la entrada) se escribe un
//! mensaje propio con el mismo prefijo.
//!
//! `vscode` es el mismo relé con DOS perfiles (`UserPromptSubmit` y `SessionStart` de VS Code) que
//! reutilizan los eventos `user-prompt` y `session-start` del demonio con cliente `vscode`; el
//! contrato de salida de VS Code lleva el nombre del evento en `hookEventName`.
//!
//! Puerta pública: [`user_prompt`], [`subagent_start`], [`post_model_switch`], [`session_start`],
//! [`vscode`].

use super::demonio::{aviso_inalcanzable, con_limite, pedir_hook, Desenlace, Peticion};
use super::{entrada_vacia, Contexto, Resultado};
use crate::compat_js::{es_verdadero_js, recortar_js};
use crate::error::ErrorHook;
use crate::instalador::hooks_claude::timeout_de;
use crate::json::{escribir, leer, objeto, Objeto, Valor};
use std::time::Duration;

/// Margen que el tope propio de un hook deja por debajo del timeout que el instalador cablea en
/// el host. Causa raíz: con el mismo plazo (o con uno mayor, como los 30 s de `user-prompt` frente
/// a 15 s) el host mata el proceso antes de que el tope actúe y el hook muere sin su salida
/// segura. El margen cubre el arranque del proceso y la escritura de la salida.
const MARGEN_SOBRE_EL_HOST: Duration = Duration::from_secs(2);

/// Tope propio de un hook cuyo host le concede `timeout_s` segundos: ese plazo menos
/// [`MARGEN_SOBRE_EL_HOST`]. Único dueño del margen: los relés de Claude Code, los de Antigravity
/// y `stopfailure` derivan de aquí su plazo, de modo que subir el timeout cableado mueve el tope.
pub(super) fn tope_bajo_el_host(timeout_s: u32) -> Duration {
    Duration::from_secs(u64::from(timeout_s)).saturating_sub(MARGEN_SOBRE_EL_HOST)
}

/// De dónde sale el tope de seguridad de un relé.
enum Limite {
    /// El timeout del host para ese guion (`timeout_de`, ÚNICO dueño del plazo) menos
    /// [`MARGEN_SOBRE_EL_HOST`]: subir o bajar el plazo cableado mueve el tope con él.
    SegunHost(&'static str),
    /// Un tope propio ya por debajo del host (hook observacional que no debe esperar).
    Fijo(Duration),
}

impl Limite {
    /// El plazo concreto.
    fn duracion(&self) -> Duration {
        match self {
            Limite::SegunHost(guion) => tope_bajo_el_host(timeout_de(guion)),
            Limite::Fijo(d) => *d,
        }
    }
}

/// Diferencias de contrato entre los tres relés.
struct Perfil {
    /// Nombre del hook en `hook.event` y en el aviso de demonio inalcanzable.
    hook: &'static str,
    /// Cliente que declara el adaptador; `None` no viaja (el runner usa `claude-code`).
    cliente_id: Option<&'static str>,
    /// Tope de seguridad del guion de Node (`setTimeout` global), siempre por debajo del timeout
    /// que el instalador cablea (ver [`Limite`]).
    limite: Limite,
    /// `true`: stdout es el `output` del demonio y el código su `exitCode`. `false`: hook
    /// observacional, stdout siempre `{}` y código 0 (el resultado del demonio no se mira).
    emite_salida: bool,
    /// Stdout «sin nada que decir»: `""` (mudo) o `{}`.
    base: &'static str,
    /// Aviso por stderr cuando la entrada no es JSON; `None` = en silencio.
    aviso_no_json: Option<&'static str>,
    /// Aviso por stderr al agotarse el tope; `None` = en silencio.
    aviso_limite: Option<&'static str>,
    /// Prefijo del aviso de error interno (`<prefijo><mensaje>`).
    prefijo_error: &'static str,
    /// Ajusta el evento antes de enviarlo al demonio (el valor por defecto que el guion de Node
    /// aplicaba ANTES de despachar y que el runner del demonio no conoce).
    preparar: fn(&Valor) -> Valor,
    /// Da forma de contrato del cliente al `output` del demonio. `None` = error de serialización.
    envolver: fn(String) -> Option<String>,
}

/// Cliente de los relés de Claude Code.
pub(super) const CLAUDE_CODE: &str = "claude-code";

/// Evento sin tocar.
fn tal_cual(evento: &Valor) -> Valor {
    evento.clone()
}

/// Salida sin envolver.
fn texto_plano(texto: String) -> Option<String> {
    Some(texto)
}

/// `SessionStart`: `source: event.source || 'startup'`. El runner del demonio lee `source ?? null`
/// y un arranque sin origen se trataría como reanudación; el guion de Node lo fijaba aquí, y un
/// valor «falso» de JavaScript (`""`, `0`, `null`) también cae a `startup`.
fn con_origen_por_defecto(evento: &Valor) -> Valor {
    let Valor::Objeto(o) = evento else {
        return evento.clone();
    };
    let mut o = o.clone();
    if !o.obtener("source").is_some_and(es_verdadero_js) {
        o.insertar("source", Valor::Texto("startup".to_string()));
    }
    Valor::Objeto(o)
}

/// `SessionStart` de Claude Code: el texto va como `additionalContext`; sin texto (o solo
/// espacios), `{}` y no se inyecta nada.
fn contexto_de_arranque(texto: String) -> Option<String> {
    if recortar_js(&texto).is_empty() {
        return Some("{}".to_string());
    }
    escribir(&objeto([(
        "hookSpecificOutput",
        objeto([
            ("hookEventName", Valor::Texto("SessionStart".to_string())),
            ("additionalContext", Valor::Texto(texto)),
        ]),
    )]))
    .ok()
}

/// Entrada de VS Code hacia el contrato del demonio: `prompt` o `source`, la carpeta (sin ella el
/// demonio no sabe de qué proyecto son el traspaso y los pendientes) y el id de sesión, que VS Code
/// manda en camelCase. Los demás campos comunes no se reenvían: el demonio no los lee.
fn vscode_con(evento: &Valor, campo: &str) -> Valor {
    let mut o = Objeto::new();
    for campo in [campo, "cwd"] {
        if let Some(v) = evento.campo(campo) {
            o.insertar(campo, v.clone());
        }
    }
    if let Some(s) = evento.campo("sessionId") {
        o.insertar("session_id", s.clone());
    }
    Valor::Objeto(o)
}

fn vscode_prompt(evento: &Valor) -> Valor {
    vscode_con(evento, "prompt")
}

fn vscode_arranque(evento: &Valor) -> Valor {
    vscode_con(evento, "source")
}

/// Contrato de salida de VS Code: el texto entra como `additionalContext` bajo el nombre del
/// evento; sin texto (o solo espacios), `{}`. Sin salto final, como el resto de relés.
fn contexto_vscode(nombre: &str, texto: String) -> Option<String> {
    if recortar_js(&texto).is_empty() {
        return Some("{}".to_string());
    }
    escribir(&objeto([(
        "hookSpecificOutput",
        objeto([
            ("hookEventName", Valor::Texto(nombre.to_string())),
            ("additionalContext", Valor::Texto(texto)),
        ]),
    )]))
    .ok()
}

fn vscode_envolver_prompt(texto: String) -> Option<String> {
    contexto_vscode("UserPromptSubmit", texto)
}

fn vscode_envolver_arranque(texto: String) -> Option<String> {
    contexto_vscode("SessionStart", texto)
}

impl Perfil {
    fn nada(&self) -> Resultado {
        Resultado {
            stdout: self.base.to_string(),
            ..Resultado::default()
        }
    }

    fn con_aviso(&self, aviso: Option<&str>) -> Resultado {
        match aviso {
            Some(a) => self.nada().con_aviso(a),
            None => self.nada(),
        }
    }

    fn error(&self, mensaje: &str) -> Resultado {
        self.nada()
            .con_aviso(&format!("{}{mensaje}", self.prefijo_error))
    }
}

const USER_PROMPT: Perfil = Perfil {
    hook: "user-prompt",
    cliente_id: Some(CLAUDE_CODE),
    limite: Limite::SegunHost("hook-user-prompt.js"),
    emite_salida: true,
    base: "",
    aviso_no_json: Some("[engram hook] omitido: JSON de stdin no parseable"),
    aviso_limite: Some("[engram hook] timeout, omitiendo inyección"),
    prefijo_error: "[engram hook] error: ",
    preparar: tal_cual,
    envolver: texto_plano,
};

const SUBAGENT_START: Perfil = Perfil {
    hook: "subagent-start",
    cliente_id: Some(CLAUDE_CODE),
    limite: Limite::SegunHost("hook-subagent-start.js"),
    emite_salida: true,
    base: "",
    aviso_no_json: Some("[engram subagent-hook] omitido: stdin no parseable"),
    aviso_limite: None,
    prefijo_error: "[engram subagent-hook] error: ",
    preparar: tal_cual,
    envolver: texto_plano,
};

const POST_MODEL_SWITCH: Perfil = Perfil {
    hook: "post-model-switch",
    cliente_id: None,
    limite: Limite::Fijo(Duration::from_secs(5)),
    emite_salida: false,
    base: "{}",
    aviso_no_json: None,
    aviso_limite: None,
    prefijo_error: "[hook-postmodelswitch] ",
    preparar: tal_cual,
    envolver: texto_plano,
};

/// `SessionStart` (`bin/hook-session-start.js`): sin demonio no existe el modo directo de Node
/// (D-2), así que va por `hook.event`. Cualquier fallo da `{}` (el arranque nunca bloquea al
/// agente) y el código de salida es siempre 0.
const SESSION_START: Perfil = Perfil {
    hook: "session-start",
    cliente_id: Some(CLAUDE_CODE),
    limite: Limite::SegunHost("hook-session-start.js"),
    emite_salida: true,
    base: "{}",
    aviso_no_json: None,
    aviso_limite: None,
    prefijo_error: "[hook-session-start] ",
    preparar: con_origen_por_defecto,
    envolver: contexto_de_arranque,
};

/// Hook de VS Code (`bin/hook-vscode.js`) en su perfil de `UserPromptSubmit`. Sin demonio no hay
/// modo directo (D-2): cualquier fallo da `{}` y el código es siempre 0.
const VSCODE_PROMPT: Perfil = Perfil {
    hook: "user-prompt",
    cliente_id: Some("vscode"),
    limite: Limite::SegunHost("hook-vscode.js"),
    emite_salida: true,
    base: "{}",
    aviso_no_json: None,
    aviso_limite: None,
    prefijo_error: "[hook-vscode] ",
    preparar: vscode_prompt,
    envolver: vscode_envolver_prompt,
};

/// Hook de VS Code en su perfil de `SessionStart`.
const VSCODE_ARRANQUE: Perfil = Perfil {
    hook: "session-start",
    cliente_id: Some("vscode"),
    limite: Limite::SegunHost("hook-vscode.js"),
    emite_salida: true,
    base: "{}",
    aviso_no_json: None,
    aviso_limite: None,
    prefijo_error: "[hook-vscode] ",
    preparar: vscode_arranque,
    envolver: vscode_envolver_arranque,
};

/// Hook `UserPromptSubmit`: el texto que devuelve el demonio entra como contexto del turno.
pub fn user_prompt(ctx: &mut Contexto, crudo: &str) -> Resultado {
    ejecutar(ctx, crudo, &USER_PROMPT)
}

/// Hook `SubagentStart`: el JSON `additionalContext` que devuelve el demonio llega al subagente.
pub fn subagent_start(ctx: &mut Contexto, crudo: &str) -> Resultado {
    ejecutar(ctx, crudo, &SUBAGENT_START)
}

/// Hook `SessionStart`: el bloque de arranque (ADN, preferencias, handoff) entra como
/// contexto adicional al abrir la ventana.
pub fn session_start(ctx: &mut Contexto, crudo: &str) -> Resultado {
    ejecutar(ctx, crudo, &SESSION_START)
}

/// Hook de VS Code: elige el perfil por `hookEventName`; cualquier otro evento (o una entrada que
/// no es JSON) no inyecta nada y no molesta al demonio.
pub fn vscode(ctx: &mut Contexto, crudo: &str) -> Resultado {
    let nombre = leer(crudo).ok().and_then(|e| {
        e.campo("hookEventName")
            .and_then(Valor::como_texto)
            .map(str::to_string)
    });
    match nombre.as_deref() {
        Some("UserPromptSubmit") => ejecutar(ctx, crudo, &VSCODE_PROMPT),
        Some("SessionStart") => ejecutar(ctx, crudo, &VSCODE_ARRANQUE),
        _ => VSCODE_PROMPT.nada(),
    }
}

/// Hook `PostModelSwitch`: observacional, el demonio anota el modelo y el hook responde `{}`.
pub fn post_model_switch(ctx: &mut Contexto, crudo: &str) -> Resultado {
    ejecutar(ctx, crudo, &POST_MODEL_SWITCH)
}

/// Corre el relé bajo el tope de tiempo del perfil.
///
/// Por qué en un hilo con tope: el demonio puede no contestar (cargando el modelo, colgado) y
/// el cliente mata al hook por tiempo con una salida indefinida; con el tope el hook sale
/// antes, con la salida segura. El contexto y la entrada se clonan porque el hilo es
/// independiente y puede quedar abandonado.
fn ejecutar(ctx: &mut Contexto, crudo: &str, perfil: &'static Perfil) -> Resultado {
    let ctx = ctx.clone();
    let crudo = crudo.to_string();
    con_limite(perfil.limite.duracion(), move || {
        servir(&ctx, &crudo, perfil)
    })
    .unwrap_or_else(|| perfil.con_aviso(perfil.aviso_limite))
}

/// Por dónde se usa Claude Code (`cli`, `claude-vscode`, `sdk-cli`...): lo dice el entorno que el
/// cliente da a sus hooks, que el demonio no ve. Sirve para saber si hay una persona delante.
const VARIABLE_DE_SUPERFICIE: &str = "CLAUDE_CODE_ENTRYPOINT";

pub(super) fn superficie_de<'a>(ctx: &'a Contexto, cliente: Option<&str>) -> Option<&'a str> {
    (cliente == Some(CLAUDE_CODE))
        .then(|| ctx.config.texto(VARIABLE_DE_SUPERFICIE))
        .flatten()
}

/// Superficies de Claude Code que lanza un programa: `sdk-cli`, `sdk-ts`, `sdk-py`.
const SUPERFICIE_DE_PROGRAMA: &str = "sdk-";

/// ¿La sesión la lanzó un programa? Entonces no hay nadie a quien decirle nada, y pedir otra respuesta
/// al cerrar sustituiría a la que el programa está esperando.
pub(crate) fn la_lanza_un_programa(superficie: Option<&str>) -> bool {
    superficie.is_some_and(|s| s.starts_with(SUPERFICIE_DE_PROGRAMA))
}

fn servir(ctx: &Contexto, crudo: &str, perfil: &Perfil) -> Resultado {
    if entrada_vacia(crudo) {
        return perfil.nada();
    }
    // El JSON se analiza SIN recortar: los guiones de Node pasaban la entrada cruda a
    // `JSON.parse`, que solo admite el espacio en blanco de JSON (no NBSP y compañía).
    let Ok(evento) = leer(crudo) else {
        return perfil.con_aviso(perfil.aviso_no_json);
    };
    if evento.es_nulo() {
        // Node lanzaba aquí un `TypeError` de V8 al leer `event.session_id` (decisión D-5).
        return perfil.error(
            &ErrorHook::EntradaNula {
                campo: "session_id",
            }
            .to_string(),
        );
    }
    let enviado = (perfil.preparar)(&evento);
    let peticion = Peticion {
        hook: perfil.hook,
        payload: &enviado,
        // Una entrada que no es objeto (un número, una lista) no tiene `session_id`: `undefined`.
        // Se lee del evento YA preparado: el perfil de VS Code lo traduce desde `sessionId`.
        sesion: enviado.campo("session_id"),
        cliente_id: perfil.cliente_id,
        superficie: superficie_de(ctx, perfil.cliente_id),
        ambito: None,
    };
    match pedir_hook(ctx, &peticion) {
        Desenlace::Desactivado => perfil.nada(),
        Desenlace::Inalcanzable(codigo) => perfil
            .nada()
            .con_aviso(&aviso_inalcanzable(perfil.hook, &codigo)),
        Desenlace::Servido(_) if !perfil.emite_salida => perfil.nada(),
        Desenlace::Servido(respuesta) => match respuesta.salida_texto() {
            Some(texto) => match (perfil.envolver)(texto) {
                Some(stdout) => Resultado {
                    stdout,
                    stderr: String::new(),
                    // Un hook de inyección envuelta (JSON del contrato) sale siempre con 0.
                    codigo: if perfil.base == "{}" {
                        0
                    } else {
                        respuesta.codigo
                    },
                },
                None => perfil.error("no se pudo serializar el contexto"),
            },
            None => perfil.error("el demonio devolvió un output que no es texto"),
        },
    }
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::config::Config;
    use crate::rutas::Rutas;

    fn contexto() -> Contexto {
        Contexto::nuevo(
            Config::desde_pares(std::iter::empty::<(String, String)>()),
            Rutas::desde_raiz("/raiz-que-no-existe"),
        )
    }

    fn evento(texto: &str) -> Valor {
        leer(texto).unwrap()
    }

    #[test]
    fn el_origen_por_defecto_es_startup_con_la_regla_de_or_de_javascript() {
        let origen = |e: &str| {
            con_origen_por_defecto(&evento(e))
                .campo("source")
                .and_then(Valor::como_texto)
                .map(str::to_string)
        };
        assert_eq!(origen(r#"{}"#).as_deref(), Some("startup"));
        assert_eq!(origen(r#"{"source":""}"#).as_deref(), Some("startup"));
        assert_eq!(origen(r#"{"source":null}"#).as_deref(), Some("startup"));
        assert_eq!(origen(r#"{"source":0}"#).as_deref(), Some("startup"));
        assert_eq!(
            origen(r#"{"source":"compact"}"#).as_deref(),
            Some("compact")
        );
        assert_eq!(origen(r#"{"source":"fork"}"#).as_deref(), Some("fork"));
        // Una entrada que no es objeto no tiene `source`: se envía tal cual.
        assert_eq!(con_origen_por_defecto(&evento("[1]")), evento("[1]"));
    }

    #[test]
    fn el_contexto_de_arranque_es_el_json_del_contrato_de_claude_code() {
        // Misma serialización que `JSON.stringify` (sin escapar lo no ASCII, con escapes de control).
        assert_eq!(
            contexto_de_arranque("hola \"mundo\"\nñ 🧠".to_string()).as_deref(),
            Some(
                r#"{"hookSpecificOutput":{"hookEventName":"SessionStart","additionalContext":"hola \"mundo\"\nñ 🧠"}}"#
            )
        );
        for vacio in ["", "   ", "\n\t "] {
            assert_eq!(
                contexto_de_arranque(vacio.to_string()).as_deref(),
                Some("{}")
            );
        }
    }

    #[test]
    fn session_start_sin_nada_que_decir_da_llave_vacia_y_sale_con_cero() {
        let ctx = contexto();
        for crudo in ["", "  \n", "no es json"] {
            let r = servir(&ctx, crudo, &SESSION_START);
            assert_eq!(r.stdout, "{}", "{crudo:?}");
            assert_eq!(r.stderr, "", "{crudo:?}");
            assert_eq!(r.codigo, 0);
        }
        // `null`: en Node reventaba al leer `event.session_id` y el hook avisaba y daba `{}`.
        let r = servir(&ctx, "null", &SESSION_START);
        assert_eq!(r.stdout, "{}");
        assert!(
            r.stderr.starts_with("[hook-session-start] "),
            "{:?}",
            r.stderr
        );
        assert_eq!(r.codigo, 0);
    }

    /// El tope propio de cada relé queda SIEMPRE por debajo del timeout que cablea el host, y el
    /// de `user-prompt` es el de verdad (15 s del host menos el margen), no los 30 s de antes.
    #[test]
    fn el_tope_de_cada_rele_actua_antes_que_el_host() {
        assert_eq!(
            USER_PROMPT.limite.duracion(),
            std::time::Duration::from_secs(13)
        );
        for (perfil, guion) in [
            (&USER_PROMPT, "hook-user-prompt.js"),
            (&SUBAGENT_START, "hook-subagent-start.js"),
            (&SESSION_START, "hook-session-start.js"),
            (&VSCODE_PROMPT, "hook-vscode.js"),
            (&VSCODE_ARRANQUE, "hook-vscode.js"),
            (&POST_MODEL_SWITCH, "hook-postmodelswitch.js"),
        ] {
            let host = std::time::Duration::from_secs(u64::from(timeout_de(guion)));
            assert!(perfil.limite.duracion() < host, "{guion}");
        }
    }
}
