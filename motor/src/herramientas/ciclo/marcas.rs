//! `mark_useful` (`handleMarkUseful` de Node): la señal de utilidad REAL de un Spark, en forma
//! simple (`memory_id` + `value`) o por lote (`marks`), nunca las dos.
//!
//! Cada marca aplicada deja un evento `mark_useful` para el canario (la recompensa del bucle
//! adaptativo: sin evento con instante no hay atribución al recall que sirvió el Spark). Lo
//! escribe el llamador con [`super::super::contexto::Efectos`].
//!
//! El lote va en UNA transacción (en Node cada marca era una escritura suelta): una marca inválida
//! se informa en `errors` y no aborta las demás, como allí; un fallo de la base las deshace todas.
//!
//! Puerta pública: [`mark_useful`].

use super::super::argumentos::numero_o_nan;
use super::super::contexto::{Base, Contexto, EventoCanario};
use super::super::respuesta::Respuesta;
use crate::almacen::uso::{marcar_util, marcar_util_lote, Marca, ResultadoMarca};
use crate::almacen::IdMemoria;
use crate::compat_js::{a_fijo_js, iso_desde_ms, numero_js};
use crate::hooks::canario::FUENTE_MARCA_UTIL;
use crate::json::{objeto, Objeto, Valor};

/// `mark_useful`. Nunca lanza.
pub fn mark_useful<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let (id, valor) = (args.campo("memory_id"), args.campo("value"));
    let simple = id.is_some() || valor.is_some();
    let lote = args.campo("marks").and_then(Valor::como_lista);
    match (simple, lote) {
        (true, Some(_)) => Respuesta::Error(
            "mark_useful: usa SOLO una forma — `memory_id`+`value` (single) o `marks` (batch)."
                .to_string(),
        ),
        (false, None) => Respuesta::Error(
            "mark_useful: faltan parámetros. Usa `memory_id`+`value` o `marks: [{memory_id, value}, ...]`."
                .to_string(),
        ),
        (true, None) => match (id, valor) {
            (Some(id), Some(valor)) => una(cx, id, valor),
            _ => Respuesta::Error(
                "mark_useful (single): `memory_id` y `value` son ambos obligatorios.".to_string(),
            ),
        },
        (false, Some(marcas)) => varias(cx, marcas),
    }
}

/// Forma simple.
fn una<B: Base>(cx: &mut Contexto<'_, B>, id: &Valor, valor: &Valor) -> Respuesta {
    let (n_id, n_valor) = (numero_o_nan(Some(id)), numero_o_nan(Some(valor)));
    let r = match cx
        .base
        .con(|a| a.escribir(|t| marcar_util(t, n_id, n_valor)))
    {
        Ok(r) => r,
        Err(e) => return Respuesta::Error(format!("mark_useful: {}", e.mensaje_cliente())),
    };
    cx.efectos.canario.push(evento(vec![(r.id, valor.clone())]));
    Respuesta::Json(objeto([
        ("applied", Valor::Numero(1.0)),
        ("updated", Valor::Lista(vec![fila(&r)])),
        ("errors", Valor::Lista(Vec::new())),
    ]))
}

/// Forma por lote.
fn varias<B: Base>(cx: &mut Contexto<'_, B>, marcas: &[Valor]) -> Respuesta {
    // `marks.map(m => ({id: m.memory_id, value: m.value}))`: un elemento `null` revienta en V8
    // con este mensaje exacto (`undefined` no puede llegar por JSON).
    if marcas.iter().any(Valor::es_nulo) {
        return Respuesta::Error(
            "mark_useful: Cannot read properties of null (reading 'memory_id')".to_string(),
        );
    }
    let crudos: Vec<(Option<&Valor>, Option<&Valor>)> = marcas
        .iter()
        .map(|m| (m.campo("memory_id"), m.campo("value")))
        .collect();
    let tipadas: Vec<Marca> = crudos
        .iter()
        .map(|(i, v)| Marca {
            id: numero_o_nan(*i),
            valor: numero_o_nan(*v),
        })
        .collect();
    let lote = match cx
        .base
        .con(|a| a.escribir(|t| marcar_util_lote(t, &tipadas)))
    {
        Ok(l) => l,
        Err(e) => return Respuesta::Error(format!("mark_useful: {}", e.mensaje_cliente())),
    };
    if !lote.resultados.is_empty() {
        // `normalized.find(n => n.id === r.id)?.value ?? null`: el valor de la PRIMERA marca con
        // ese id numérico.
        let pares = lote
            .resultados
            .iter()
            .map(|r| {
                let valor = crudos
                    .iter()
                    .find(|(i, _)| i.and_then(Valor::como_numero) == Some(r.id.valor() as f64))
                    .and_then(|(_, v)| v.cloned())
                    .unwrap_or(Valor::Nulo);
                (r.id, valor)
            })
            .collect();
        cx.efectos.canario.push(evento(pares));
    }
    // Un id que no es número llega al almacén como `NaN` y su error sale sin id; Node conservaba
    // el valor crudo (`m?.id`). Esas marcas fallan SIEMPRE y en orden, así que el k-ésimo error
    // sin id es la k-ésima marca con id no numérico.
    let mut no_numericos = crudos
        .iter()
        .filter(|(i, _)| i.and_then(Valor::como_numero).is_none())
        .map(|(i, _)| *i);
    let errores = lote
        .errores
        .iter()
        .map(|(id, mensaje)| {
            let mut o = Objeto::new();
            match id {
                Some(n) => o.insertar("id", Valor::Numero(*n)),
                None => {
                    if let Some(Some(crudo)) = no_numericos.next() {
                        o.insertar("id", crudo.clone());
                    }
                }
            }
            o.insertar("error", Valor::Texto(mensaje.clone()));
            Valor::Objeto(o)
        })
        .collect();
    Respuesta::Json(objeto([
        ("applied", Valor::Numero(lote.resultados.len() as f64)),
        (
            "updated",
            Valor::Lista(lote.resultados.iter().map(fila).collect()),
        ),
        ("errors", Valor::Lista(errores)),
    ]))
}

/// Una fila de `updated`, con `Number(x.toFixed(4))` en las dos cifras.
fn fila(r: &ResultadoMarca) -> Valor {
    let cuatro = |x: f64| Valor::Numero(numero_js(&a_fijo_js(x, 4)));
    objeto([
        ("id", r.id.a_json()),
        ("importance", cuatro(r.importance)),
        ("useful_sum", cuatro(r.useful_sum)),
        (
            "recall_count",
            r.recall_count.map_or(Valor::Nulo, Valor::Numero),
        ),
        ("last_recalled_at", Valor::Numero(r.ahora as f64)),
        ("last_recalled_at_iso", Valor::Texto(iso_desde_ms(r.ahora))),
    ])
}

/// Evento `{marks: [{id, value}]}` del canario.
fn evento(pares: Vec<(IdMemoria, Valor)>) -> EventoCanario {
    let marcas = pares
        .into_iter()
        .map(|(id, valor)| objeto([("id", id.a_json()), ("value", valor)]))
        .collect();
    let mut carga = Objeto::new();
    carga.insertar("marks", Valor::Lista(marcas));
    EventoCanario {
        fuente: FUENTE_MARCA_UTIL,
        carga,
    }
}
