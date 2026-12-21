//! `health` (`handleHealth` de `engram-app.js`): `jsonResponse(runHealthCheck({db, env}))`.
//!
//! Adaptador fino: el diagnóstico es de [`crate::salud`]. Aquí solo se toman los hechos de la base
//! en UNA lectura del almacén y se diagnostica DESPUÉS, fuera de ella: el diagnóstico lee ficheros
//! de los clientes y puede interrogar al ejecutable instalado (con tope de 10 s), y nada de eso
//! debe retener el cerrojo del almacén que esperan las demás peticiones del demonio.
//!
//! Una base que no se deja ni leer no es un error de la herramienta: en Node cada comprobación
//! atrapaba el suyo y el informe lo decía; aquí igual ([`HechosCorpus::ilegible`]). Los argumentos
//! se ignoran, como en Node.

use super::super::{Base, Contexto, Respuesta};
use crate::json::Valor;
use crate::salud::{diagnosticar, HechosCorpus, Informe, Mundo};

/// `health`: autodiagnóstico de integración en JSON.
pub fn health<B: Base>(cx: &mut Contexto<'_, B>, _args: &Valor) -> Respuesta {
    let Some(mundo) = cx.entorno.salud.as_ref() else {
        return Respuesta::Error(
            "health: falta el entorno del proceso (quien llama no lo preparó)".to_string(),
        );
    };
    Respuesta::Json(informe(cx.base, mundo, cx.ahora).a_json())
}

/// El informe de salud sobre una base: UN dueño para la herramienta `health` y para
/// `GET /mcp/health?verbose=true` del REST local, de modo que el panel y el cliente MCP vean el
/// mismo diagnóstico. Los hechos se leen en UNA lectura y se diagnostica DESPUÉS, fuera del cerrojo.
pub fn informe<B: Base>(base: &B, mundo: &Mundo, ahora: i64) -> Informe {
    let hechos = base
        .con(|a| a.leer(|l| Ok(HechosCorpus::leer(l, ahora, &mundo.config))))
        .unwrap_or_else(|e| HechosCorpus::ilegible(&e.mensaje_cliente()));
    diagnosticar(&hechos, mundo, ahora)
}
