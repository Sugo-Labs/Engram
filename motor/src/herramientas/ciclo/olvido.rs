//! `forget`: borrado de una memoria (`handleForget` de Node).
//!
//! Una memoria con predecesores (eslabón o cabeza de una cadena de supersede) no se borra suelta:
//! la cadena es la auditoría del refinamiento y un borrado individual rompería su referencia. Sin
//! `cascade` se explica y no se toca nada; con `cascade` se borra el ÁRBOL entero colgado de ella
//! (también las ramas de un merge N→1) en el orden seguro que da el almacén.
//!
//! Todo en UNA transacción (lectura de la cadena incluida): en Node se leía, se decidía y se
//! borraba eslabón a eslabón sin transacción, así que un fallo a mitad de la cascada dejaba la
//! cadena partida (DA-4). La divergencia DA-3 también aplica: el vector de la lesson se borra con
//! la memoria (Node lo dejaba huérfano).
//!
//! Errores del almacén: el manejador de Node no tenía `try`, así que un fallo de la base salía por
//! el despacho como `Error en tool forget: <mensaje>`; aquí igual.
//!
//! Puerta pública: [`forget`].

use super::super::argumentos::{id_js, IdJs};
use super::super::contexto::{Base, Contexto};
use super::super::respuesta::Respuesta;
use crate::almacen::ciclo::{borrar_arbol, cadena, ids_de_cascada};
use crate::almacen::memorias::{borrar, por_id_ligera};
use crate::almacen::IdMemoria;
use crate::formato::ciclo::{borrada, cadena_bloqueada, cadena_borrada, no_existe};
use crate::json::{numero_a_texto, objeto, Valor};

/// Qué pasó dentro de la transacción.
enum Olvido {
    NoExiste,
    Bloqueada {
        longitud: usize,
        cadena: String,
        en_cascada: usize,
    },
    Cascada(Vec<IdMemoria>),
    Borrada {
        trigger: String,
        lesson: String,
    },
}

/// `forget`. Nunca lanza.
pub fn forget<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let id = match id_js(args.campo("id")) {
        IdJs::NoEntero => {
            return Respuesta::Error(
                "forget: el parámetro `id` debe ser entero positivo.".to_string(),
            )
        }
        IdJs::Inexistente(x) => return no_borrada(Valor::Numero(x), &numero_a_texto(x)),
        IdJs::Valido(id) => id,
    };
    // Causa raíz: con la verdad de JS, `"false"` o `1` bastaban para borrar el árbol entero (irreversible)
    // y el MCP no valida los argumentos contra el esquema. Solo `true` exacto cuenta, como el resto
    // de interruptores (`force`, `dry_run`, `wake`...).
    let cascada = args.campo("cascade") == Some(&Valor::Booleano(true));
    let hecho = cx.base.con(|a| {
        a.escribir(|t| {
            let Some(previa) = por_id_ligera(&t.lectura(), id)? else {
                return Ok(Olvido::NoExiste);
            };
            let c = cadena(&t.lectura(), id)?;
            let en_cascada = ids_de_cascada(&t.lectura(), id)?;
            if c.posicion > 0 && !cascada {
                let lista: Vec<String> = c.eslabones.iter().map(|e| e.id.to_string()).collect();
                return Ok(Olvido::Bloqueada {
                    longitud: c.eslabones.len(),
                    cadena: lista.join(" → "),
                    en_cascada: en_cascada.len(),
                });
            }
            if cascada && en_cascada.len() > 1 {
                return Ok(Olvido::Cascada(borrar_arbol(t, id)?));
            }
            borrar(t, id)?;
            Ok(Olvido::Borrada {
                trigger: previa.trigger,
                lesson: previa.lesson,
            })
        })
    });
    let olvido = match hecho {
        Ok(o) => o,
        Err(e) => {
            return Respuesta::Error(format!("Error en tool forget: {}", e.mensaje_cliente()))
        }
    };
    match olvido {
        Olvido::NoExiste => no_borrada(id.a_json(), &id.to_string()),
        Olvido::Bloqueada {
            longitud,
            cadena,
            en_cascada,
        } => Respuesta::Json(objeto([
            ("id", id.a_json()),
            ("deleted", Valor::Booleano(false)),
            ("is_chain_head", Valor::Booleano(true)),
            ("chain_length", Valor::Numero(longitud as f64)),
            ("cascade_count", Valor::Numero(en_cascada as f64)),
            ("chain", Valor::Texto(cadena.clone())),
            (
                "message",
                Valor::Texto(cadena_bloqueada(id, longitud, &cadena, en_cascada)),
            ),
        ])),
        Olvido::Cascada(ids) => Respuesta::Json(objeto([
            ("id", id.a_json()),
            ("deleted", Valor::Booleano(true)),
            ("cascade", Valor::Booleano(true)),
            (
                "deleted_ids",
                Valor::Lista(ids.iter().map(|i| i.a_json()).collect()),
            ),
            ("count", Valor::Numero(ids.len() as f64)),
            ("message", Valor::Texto(cadena_borrada(&ids))),
        ])),
        Olvido::Borrada { trigger, lesson } => Respuesta::Json(objeto([
            ("id", id.a_json()),
            ("deleted", Valor::Booleano(true)),
            ("message", Valor::Texto(borrada(id))),
            (
                "previous",
                objeto([
                    ("trigger", Valor::Texto(trigger)),
                    ("lesson", Valor::Texto(lesson)),
                ]),
            ),
        ])),
    }
}

/// `{id, deleted: false, message: 'No existe memoria con id=N.'}`.
fn no_borrada(id: Valor, texto: &str) -> Respuesta {
    Respuesta::Json(objeto([
        ("id", id),
        ("deleted", Valor::Booleano(false)),
        ("message", Valor::Texto(no_existe(texto))),
    ]))
}
