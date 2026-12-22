//! `correct`: corrección IN-PLACE de una memoria (`handleCorrect` + `correctMemory` de Node).
//!
//! Por qué existe junto a `supersede`: un estado que NUNCA vivió (error fresco) se corrige sin fila
//! nueva, conservando id y contadores. Sobre una versión SUPERSEDIDA no edita a ciegas ni salta a
//! la viva: informa de la cadena y exige `force` (caso real: se corrigió la muerta en vez de la
//! viva).
//!
//! Tramos: lectura (cabeza activa, memoria y cambios efectivos), vectores de lo que cambió FUERA
//! del almacén, y una transacción con la edición y el reemplazo de entidades. En Node eran dos
//! escrituras sueltas; aquí una sola (mismo criterio que DH-2): si falla, nada a medias.
//!
//! Puerta pública: [`correct`].

use super::super::argumentos::{debe_ser_texto, entidades, id_js, IdJs};
use super::super::contexto::{Base, Contexto};
use super::super::respuesta::Respuesta;
use crate::almacen::ciclo::{cabeza_activa, cadena};
use crate::almacen::grafo::poner_entidades;
use crate::almacen::memorias::{cambiar, por_id_ligera, CamposEditables};
use crate::almacen::modelo::MemoriaLigera;
use crate::almacen::pendientes::estado::{leer as leer_estado, texto_a_embeber};
use crate::almacen::IdMemoria;
use crate::captura::sanear_carga_de_memoria;
use crate::compat_js::recortar_js;
use crate::error::ErrorAlmacen;
use crate::formato::captura::{corregida, sin_cambios, supersedida_sin_force};
use crate::json::{numero_a_texto, objeto, Objeto, Valor};

/// Campos que se pueden corregir, en el orden de `allowed` (`sector` está retirado: nunca llega).
const CAMPOS: [&str; 5] = ["trigger", "lesson", "evidence", "topic", "project_scope"];

/// Lo que dice la lectura.
enum Plan {
    /// Supersedida sin `force`: la respuesta ya está decidida.
    Supersedida(Valor),
    /// Nada que cambiar.
    SinCambios,
    /// Cambios por campo (en el orden de `CAMPOS`) y si la memoria estaba redirigida.
    Cambios {
        cambios: Vec<(&'static str, Valor)>,
        redirigida: bool,
    },
}

/// `correct`. Nunca lanza.
pub fn correct<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let id = match id_js(args.campo("id")) {
        IdJs::NoEntero => {
            return Respuesta::Error(
                "correct: el parámetro `id` debe ser entero positivo.".to_string(),
            )
        }
        IdJs::Inexistente(x) => return Respuesta::Error(no_existe(&numero_a_texto(x))),
        IdJs::Valido(id) => id,
    };
    match cx
        .base
        .con(|a| a.leer(|l| Ok(por_id_ligera(l, id)?.is_some())))
    {
        Ok(true) => {}
        Ok(false) => return Respuesta::Error(no_existe(&id.to_string())),
        Err(e) => {
            return Respuesta::Error(format!("Error en tool correct: {}", e.mensaje_cliente()))
        }
    }
    let mut entrada = Objeto::new();
    for campo in CAMPOS {
        if let Some(v) = args.campo(campo) {
            entrada.insertar(campo, v.clone());
        }
    }
    let campos = sanear_carga_de_memoria(&Valor::Objeto(entrada)).carga;
    let force = args.campo("force") == Some(&Valor::Booleano(true));
    let nuevas = entidades(args);
    match corregir(cx, id, &campos, nuevas.as_deref(), force) {
        Ok(r) => r,
        Err(e) => Respuesta::Error(format!("correct: {e}")),
    }
}

fn no_existe(id: &str) -> String {
    format!("correct: no existe memoria con id={id}.")
}

/// `fields[k] !== mem[k]` con la igualdad estricta de JavaScript entre el valor pedido y la
/// columna (texto o `null`).
fn distinto(pedido: &Valor, actual: Option<&str>) -> bool {
    match (pedido, actual) {
        (Valor::Texto(p), Some(a)) => p != a,
        (Valor::Nulo, None) => false,
        _ => true,
    }
}

fn columna<'m>(m: &'m MemoriaLigera, campo: &str) -> Option<&'m str> {
    match campo {
        "trigger" => Some(&m.trigger),
        "lesson" => Some(&m.lesson),
        "evidence" => m.evidence.as_deref(),
        "topic" => m.topic.as_deref(),
        _ => m.project_scope.as_deref(),
    }
}

/// `correctMemory`.
fn corregir<B: Base>(
    cx: &Contexto<'_, B>,
    id: IdMemoria,
    campos: &Valor,
    nuevas: Option<&[String]>,
    force: bool,
) -> Result<Respuesta, String> {
    let plan = cx
        .base
        .con(|a| a.leer(|l| planificar(l, id, campos, nuevas.is_some(), force)))
        .map_err(|e| e.mensaje_cliente())?;
    let (cambios, redirigida) = match plan {
        Plan::Supersedida(j) => return Ok(Respuesta::Json(j)),
        Plan::SinCambios => {
            return Ok(Respuesta::Json(objeto([
                ("corrected", Valor::Booleano(false)),
                ("id", id.a_json()),
                ("reason", Valor::Texto("sin cambios efectivos".to_string())),
                ("message", Valor::Texto(sin_cambios(id))),
            ])))
        }
        Plan::Cambios {
            cambios,
            redirigida,
        } => (cambios, redirigida),
    };
    let mut editables = CamposEditables::default();
    for (campo, valor) in &cambios {
        let obligatorio = matches!(*campo, "trigger" | "lesson");
        // `typeof x !== 'string' || !x.trim()` en los dos obligatorios (también con un número);
        // en los opcionales `null` anula la columna y otro tipo es DH-1.
        let texto = match valor {
            Valor::Texto(t) if !obligatorio || !recortar_js(t).is_empty() => Some(t.clone()),
            Valor::Nulo if !obligatorio => None,
            _ if obligatorio => {
                return Err(format!("correctMemory: {campo} no puede quedar vacío"))
            }
            _ => return Err(debe_ser_texto(campo)),
        };
        let hueco = match *campo {
            "trigger" => &mut editables.trigger,
            "lesson" => &mut editables.lesson,
            "evidence" => &mut editables.evidence,
            "topic" => &mut editables.topic,
            _ => &mut editables.project_scope,
        };
        *hueco = Some(texto);
    }
    let vector = |c: &Option<Option<String>>| -> Result<Option<Vec<f32>>, String> {
        match c {
            Some(Some(t)) => cx
                .documentos
                .vector_de_documento(t)
                .map(Some)
                .map_err(|e| e.to_string()),
            _ => Ok(None),
        }
    };
    // Un pendiente con condición se busca por las dos cosas: corregir su título no la puede perder.
    let titulo = match &editables.trigger {
        Some(Some(t)) => {
            let estado = cx
                .base
                .con(|a| a.leer(|l| leer_estado(l, id)))
                .map_err(|e| e.mensaje_cliente())?;
            Some(Some(
                texto_a_embeber(t, estado.condicion.as_deref()).into_owned(),
            ))
        }
        _ => None,
    };
    let v_trigger = vector(&titulo)?;
    let v_leccion = vector(&editables.lesson)?;
    let actualizada = cx
        .base
        .con(|a| {
            a.escribir(|t| {
                let hecho = cambiar(
                    t,
                    id,
                    &editables,
                    v_trigger.as_deref(),
                    v_leccion.as_deref(),
                )?;
                if let Some(e) = nuevas {
                    poner_entidades(t, id, e, true)?;
                }
                Ok(hecho)
            })
        })
        .map_err(|e: ErrorAlmacen| e.mensaje_cliente())?;
    let forzada = force && redirigida;
    let nombres: Vec<&str> = cambios.iter().map(|(c, _)| *c).collect();
    let mut o = Objeto::new();
    o.insertar("corrected", Valor::Booleano(true));
    o.insertar("id", id.a_json());
    if forzada {
        o.insertar("forced_on_superseded", Valor::Booleano(true));
    }
    o.insertar(
        "changed_fields",
        Valor::Lista(
            nombres
                .iter()
                .map(|c| Valor::Texto((*c).to_string()))
                .collect(),
        ),
    );
    o.insertar("reembedded_trigger", Valor::Booleano(v_trigger.is_some()));
    o.insertar("reembedded_lesson", Valor::Booleano(v_leccion.is_some()));
    o.insertar("entities_replaced", Valor::Booleano(nuevas.is_some()));
    o.insertar("updated", Valor::Booleano(actualizada));
    o.insertar("message", Valor::Texto(corregida(id, &nombres, forzada)));
    Ok(Respuesta::Json(Valor::Objeto(o)))
}

/// Lectura de `correctMemory`: cadena si está supersedida y cambios efectivos.
fn planificar(
    l: &crate::almacen::Lectura<'_>,
    id: IdMemoria,
    campos: &Valor,
    con_entidades: bool,
    force: bool,
) -> Result<Plan, ErrorAlmacen> {
    let cabeza = cabeza_activa(l, id)?;
    if cabeza.redirigida && !force {
        let c = cadena(l, id)?;
        let motivo = supersedida_sin_force(id, c.id_cabeza);
        return Ok(Plan::Supersedida(objeto([
            ("corrected", Valor::Booleano(false)),
            ("superseded", Valor::Booleano(true)),
            ("id", id.a_json()),
            ("head_id", c.id_cabeza.a_json()),
            ("supersede_chain", c.a_json()),
            ("reason", Valor::Texto(motivo.clone())),
            ("message", Valor::Texto(motivo)),
        ])));
    }
    let Some(m) = por_id_ligera(l, id)? else {
        return Err(ErrorAlmacen::regla(format!(
            "correctMemory: id {id} no existe"
        )));
    };
    let cambios: Vec<(&'static str, Valor)> = CAMPOS
        .iter()
        .filter_map(|c| {
            let v = campos.campo(c)?;
            distinto(v, columna(&m, c)).then(|| (*c, v.clone()))
        })
        .collect();
    if cambios.is_empty() && !con_entidades {
        return Ok(Plan::SinCambios);
    }
    Ok(Plan::Cambios {
        cambios,
        redirigida: cabeza.redirigida,
    })
}
