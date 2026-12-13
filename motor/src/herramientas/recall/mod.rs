//! Herramienta `recall` (porte de `handleRecall` de `src/engram-app.js`): SOLO composición.
//!
//! Orden de Node, observable en los errores y en lo que se escribe:
//! 1. argumentos (`argumentos`): `effort` (error legible si es desconocido), `query`
//!    obligatoria, tipos ajenos (DH-1) y el objeto `options` de Node;
//! 2. embeber la consulta con quien la embebe ([`Contexto::consultas`]), FUERA del almacén; un
//!    fallo responde `recall: <mensaje>` sin haber escrito nada;
//! 3. lanzar la pregunta a la colmena con ese vector (el puente del demonio: [`crate::demonio::colmena::ColmenaDelDemonio`]);
//! 4. buscar por la rama que toque (`ramas`): experimento, reranker o llamada simple, y contar la
//!    exposición de lo que se va a servir (`recall::refrescar_servidas`, D-730: el motor ya no la
//!    escribe, porque no sabe qué sobrevive al recorte);
//! 5. sin resultados: la tarjeta del MISS (sin tocar la sesión); con resultados, el render
//!    escalonado y los puentes (`render`), la sección de la colmena y la anotación de la sesión;
//! 6. el evento `manual_recall` del canario (`canario`).
//!
//! Puerta pública: [`recall`] y [`EntornoDelRecall`].

mod argumentos;
mod canario;
pub(crate) mod comun;
mod entorno;
#[cfg(test)]
mod pruebas;
mod ramas;
mod render;

pub use entorno::EntornoDelRecall;

use super::{Base, Contexto, Respuesta};
use crate::almacen::IdMemoria;
use crate::formato::spark::Nivel;
use crate::json::Valor;
use crate::recall::refrescar_servidas;
use canario::Telemetria;

/// `recall`.
pub fn recall<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let p = match argumentos::leer(args, &cx.entorno.recall) {
        Ok(p) => p,
        Err(m) => return Respuesta::Error(format!("recall: {m}")),
    };
    let vector = match cx.consultas.vector_de_consulta(&p.consulta) {
        Ok(v) => v,
        Err(e) => return Respuesta::Error(format!("recall: {e}")),
    };
    let pregunta = cx.colmena.preguntar(&vector);
    let mut c = match ramas::buscar(cx, &p, &vector) {
        Ok(c) => c,
        Err(m) => return Respuesta::Error(format!("recall: {m}")),
    };
    // La exposición se cuenta AQUÍ, sobre lo que viaja en la respuesta (ya recortado el pool del
    // reranker e intercalados los brazos del juez) y antes del render, que la muestra (D-730).
    let (motor, ahora) = (&cx.entorno.recall.motor, cx.ahora);
    if let Err(e) = cx
        .base
        .con(|a| refrescar_servidas(a, &mut c.filas, &p.opciones, motor, ahora))
    {
        return Respuesta::Error(format!("recall: {}", e.mensaje_cliente()));
    }
    let umbral_base = cx.entorno.recall.umbral_base;
    let render = (!c.filas.is_empty()).then(|| render::escalonado(cx, &p, &c.filas, &c.notas));
    let mut texto = match &render {
        Some(r) => r.texto.clone(),
        None => render::tarjeta_miss(&p.consulta, p.opciones.umbral.unwrap_or(umbral_base)),
    };
    // La colmena se anexa tras los puentes, ya compuesto todo lo local. Sus Sparks no tocan la
    // sesión ni la exposición local.
    let colmena = pregunta.map(|q| {
        let (seccion, meta) = q.recoger();
        if !seccion.is_empty() {
            texto.push('\n');
            texto.push_str(&seccion);
        }
        meta
    });
    if let Some(r) = &render {
        // Solo cuentan como servidos los que viajaron COMPLETOS: la cola y los stubs nunca
        // pagaron su lesson y no deben quedar vetados.
        let completos: Vec<IdMemoria> = c
            .filas
            .iter()
            .zip(&r.niveles)
            .filter(|(_, n)| **n == Nivel::Completo)
            .map(|(f, _)| f.memoria.id)
            .collect();
        cx.sesion.anotar(&completos);
    }
    let evento = canario::evento(
        &p,
        &c,
        Telemetria {
            umbral_base,
            render: render.as_ref(),
            texto: &texto,
            colmena,
        },
    );
    cx.efectos.canario.push(evento);
    Respuesta::Texto(texto)
}
