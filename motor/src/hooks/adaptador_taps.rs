//! Hooks `PreToolUse`, `PostToolUse` y `PostToolUseFailure` de Claude Code.
//!
//! Los tres hacen lo mismo con un evento distinto: tras decidir con los taps del
//! genoma (ver [`super::taps`]), responden con `additionalContext` si hay algo que
//! inyectar o con `{}` si no. Solo INYECTAN contexto (advisory); nunca bloquean ni
//! deciden permisos. Una sola implementación parametrizada por `Evento` evita
//! tres copias que divergirían.
//!
//! Puerta pública: [`pretooluse`], [`posttooluse`], [`posttoolusefailure`].

use super::esqueleto::adaptador;
use super::genoma::{ruta_genoma, Genoma};
use super::taps::decidir;
use super::{Contexto, Resultado};
use crate::compat_js::{a_cadena_js, es_verdadero_js, recortar_js};
use crate::error::ErrorHook;
use crate::json::{Objeto, Valor};

/// Cliente de este adaptador: es de Claude Code, fijo, sin heurística de detección.
const CLIENTE: &str = "claude-code";

/// Datos propios de cada uno de los tres hooks.
struct Evento {
    /// Nombre del evento de Claude Code; también `hookEventName` de la salida.
    nombre: &'static str,
    /// Prefijo de los avisos por stderr.
    etiqueta: &'static str,
}

/// Hook `PreToolUse`.
pub fn pretooluse(ctx: &mut Contexto, crudo: &str) -> Resultado {
    ejecutar(
        ctx,
        crudo,
        &Evento {
            nombre: "PreToolUse",
            etiqueta: "hook-pretooluse",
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
        },
    )
}

fn ejecutar(ctx: &mut Contexto, crudo: &str, evento: &Evento) -> Resultado {
    adaptador(evento.etiqueta, crudo, |entrada| {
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
        let texto = decidir(ctx, &genoma, evento.nombre, &sesion, &herramienta, CLIENTE);
        if recortar_js(&texto).is_empty() {
            // Sin tap que inyectar (cerrojo vigente, herramienta sin coincidencia o desactivado).
            return Ok(Resultado::vacio());
        }
        Ok(Resultado::json(&Valor::Objeto(Objeto::desde_pares(vec![
            (
                "hookSpecificOutput".to_string(),
                Valor::Objeto(Objeto::desde_pares(vec![
                    (
                        "hookEventName".to_string(),
                        Valor::Texto(evento.nombre.to_string()),
                    ),
                    ("additionalContext".to_string(), Valor::Texto(texto)),
                ])),
            ),
        ]))))
    })
}
