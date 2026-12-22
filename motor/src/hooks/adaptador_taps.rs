//! Hooks `PreToolUse`, `PostToolUse` y `PostToolUseFailure` de Claude Code.
//!
//! Los tres hacen lo mismo con un evento distinto: tras decidir con los taps del
//! genoma (ver [`super::taps`]), responden con `additionalContext` si hay algo que
//! inyectar o con `{}` si no. Una sola implementación parametrizada por `Evento` evita
//! tres copias que divergirían.
//!
//! Los taps solo INYECTAN contexto (advisory). Lo único que puede DENEGAR una herramienta es el
//! freno de las capas de preferencias ([`super::guardas`]), que se consulta ANTES de los taps en
//! `PreToolUse` (si deniega, el tap no se consume: no llegaría a verse) y marca la carga de una
//! capa en `PostToolUse`.
//!
//! En `PostToolUse`, las consolas (Bash y PowerShell) van aparte: solo interesa si han guardado un
//! commit ([`super::pendientes`]). Corren con cada orden, así que ni se carga el genoma.
//!
//! Puerta pública: [`pretooluse`], [`posttooluse`], [`posttoolusefailure`].

use super::esqueleto::adaptador;
use super::genoma::{ruta_genoma, Genoma};
use super::guardas::cliente as guardas;
use super::pendientes;
use super::taps::{decidir, Destinatario};
use super::{Contexto, Resultado};
use crate::compat_js::{a_cadena_js, es_verdadero_js, recortar_js};
use crate::error::ErrorHook;
use crate::json::{objeto, Valor};

/// Cliente de este adaptador: es de Claude Code, fijo, sin heurística de detección.
const CLIENTE: &str = "claude-code";

/// Datos propios de cada uno de los tres hooks.
struct Evento {
    /// Nombre del evento de Claude Code; también `hookEventName` de la salida.
    nombre: &'static str,
    /// Prefijo de los avisos por stderr.
    etiqueta: &'static str,
    /// Qué hace con él el freno de las capas.
    guarda: Guarda,
}

/// Papel de las guardas de las capas en cada uno de los tres eventos.
#[derive(Clone, Copy)]
enum Guarda {
    /// `PreToolUse`: el freno puede denegar la herramienta.
    Freno,
    /// `PostToolUse`: se anota la capa cargada.
    Marca,
    /// `PostToolUseFailure`: una herramienta que falló no cargó nada.
    Ninguna,
}

/// Hook `PreToolUse`.
pub fn pretooluse(ctx: &mut Contexto, crudo: &str) -> Resultado {
    ejecutar(
        ctx,
        crudo,
        &Evento {
            nombre: "PreToolUse",
            etiqueta: "hook-pretooluse",
            guarda: Guarda::Freno,
        },
    )
}

/// Hook `PostToolUse`.
pub fn posttooluse(ctx: &mut Contexto, crudo: &str) -> Resultado {
    ejecutar(
        ctx,
        crudo,
        &Evento {
            nombre: "PostToolUse",
            etiqueta: "hook-posttooluse",
            guarda: Guarda::Marca,
        },
    )
}

/// Hook `PostToolUseFailure`.
pub fn posttoolusefailure(ctx: &mut Contexto, crudo: &str) -> Resultado {
    ejecutar(
        ctx,
        crudo,
        &Evento {
            nombre: "PostToolUseFailure",
            etiqueta: "hook-posttoolusefailure",
            guarda: Guarda::Ninguna,
        },
    )
}

fn ejecutar(ctx: &mut Contexto, crudo: &str, evento: &Evento) -> Resultado {
    adaptador(evento.etiqueta, crudo, |entrada| {
        if matches!(evento.guarda, Guarda::Marca) && pendientes::es_de_consola(entrada) {
            return Ok(pendientes::tras_herramienta(ctx, entrada)
                .map_or_else(Resultado::vacio, |nota| {
                    contexto_adicional(evento.nombre, nota)
                }));
        }
        // El genoma se carga antes de mirar la entrada, como el `import` de Node: un
        // genoma roto debe verse siempre, no solo cuando el interruptor está encendido.
        let genoma = Genoma::cargar(&ruta_genoma(ctx.rutas.raiz()))?;
        if entrada.es_nulo() {
            return Err(ErrorHook::EntradaNula {
                campo: "session_id",
            });
        }
        // `sessionId = 'default'` de JS solo se aplica a `undefined`: un `session_id: null`
        // entra como la cadena "null" en la clave del cerrojo, no como `default`.
        let sesion = entrada
            .campo("session_id")
            .map_or_else(|| "default".to_string(), a_cadena_js);
        // `event.tool_name || ''`: cualquier valor falso se convierte en cadena vacía; uno
        // verdadero que no sea texto se convierte con `String()` al probar el matcher.
        let herramienta = entrada
            .campo("tool_name")
            .filter(|v| es_verdadero_js(v))
            .map(a_cadena_js)
            .unwrap_or_default();
        // Las guardas de las capas, con el mismo `entrada` ya leído. El freno va ANTES de los taps:
        // si deniega, el tap no se consume (el cerrojo se sellaría y el aviso no llegaría a verse).
        match evento.guarda {
            Guarda::Freno => {
                if let Some(denegacion) = guardas::antes(ctx, entrada) {
                    return Ok(denegacion);
                }
            }
            Guarda::Marca => guardas::despues(ctx, entrada),
            Guarda::Ninguna => {}
        }
        let agente = entrada
            .campo("agent_id")
            .filter(|v| es_verdadero_js(v))
            .map(a_cadena_js);
        let destinatario = Destinatario {
            sesion: &sesion,
            agente: agente.as_deref(),
        };
        let texto = decidir(
            ctx,
            &genoma,
            evento.nombre,
            destinatario,
            &herramienta,
            CLIENTE,
        );
        if recortar_js(&texto).is_empty() {
            // Sin tap que inyectar (cerrojo vigente, herramienta sin coincidencia o desactivado).
            return Ok(Resultado::vacio());
        }
        Ok(contexto_adicional(evento.nombre, texto))
    })
}

/// El JSON con el que Claude Code añade `texto` al contexto del modelo.
fn contexto_adicional(evento: &str, texto: String) -> Resultado {
    Resultado::json(&objeto([(
        "hookSpecificOutput",
        objeto([
            ("hookEventName", Valor::Texto(evento.to_string())),
            ("additionalContext", Valor::Texto(texto)),
        ]),
    )]))
}
