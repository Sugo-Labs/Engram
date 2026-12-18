//! Preferencias del usuario: `get_preferences`, `set_preference`, `edit_preference` y
//! `delete_preference` (los manejadores de Node y la clase `Preferences` de `src/preferences.js`).
//!
//! Una preferencia es el carril PUSH de reglas del usuario: vive SIN vector (no entra en el recall)
//! y se entrega por el espejo de fichero que importa el cliente. Por eso todo cambio deja en
//! `Efectos::espejo` el conjunto de preferencias tras él, leídas en la MISMA transacción que lo hizo, y
//! quien llama regenera el fichero ([`crate::espejo_preferencias`]). Un `edit` sin cambios efectivos
//! no toca nada, tampoco el espejo.
//!
//! El render es el mismo de `get_preferences` y del espejo ([`render_base_e_indice`]): capa base más
//! índice de capas.
//!
//! Argumentos de otro tipo: en `set_preference`, DH-1; en `edit_preference`, el `trigger` o la
//! `lesson` que no son texto dan el mensaje propio de Node («no puede quedar vacío»); el `id`, como
//! en todas, [`id_obligatorio`].
//!
//! Cada operación tiene su NÚCLEO estructurado ([`guardar`], [`editar`], [`eliminar`], [`activas`]):
//! la herramienta lo formatea como texto y el REST local (`/mcp/*_preference`) como JSON. Un solo
//! dueño de la regla (gate «solo preferencias», no dejar campos vacíos, espejo en la misma
//! transacción) para que las dos superficies no diverjan.
//!
//! Puerta pública: [`get_preferences`], [`set_preference`], [`edit_preference`],
//! [`delete_preference`] y los núcleos.

use super::super::argumentos::{debe_ser_numero, debe_ser_texto, id_obligatorio, IdObligatorio};
use super::super::contexto::{Base, Contexto};
use super::super::respuesta::Respuesta;
use crate::almacen::memorias::{borrar, cambiar, por_id_ligera, CamposEditables};
use crate::almacen::preferencias::{guardar_preferencia, leer_conjunto, Conjunto, Entrada};
use crate::almacen::{IdMemoria, Lectura};
use crate::compat_js::{es_verdadero_js, recortar_js};
use crate::error::ErrorAlmacen;
use crate::formato::preferencias::render_base_e_indice;
use crate::json::{objeto, Valor};

/// `get_preferences`: el render Markdown de la capa base más el índice de las demás capas.
pub fn get_preferences<B: Base>(cx: &mut Contexto<'_, B>, _args: &Valor) -> Respuesta {
    match cx.base.con(|a| a.leer(leer_conjunto)) {
        Ok(c) => Respuesta::Texto(render_base_e_indice(&c)),
        Err(e) => Respuesta::Error(format!("get_preferences: {}", e.mensaje_cliente())),
    }
}

/// `set_preference`: crea la preferencia o, si ya existe idéntica, la toca (sube en el orden).
pub fn set_preference<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let (trigger, lesson) = (args.campo("trigger"), args.campo("lesson"));
    if !trigger.is_some_and(es_verdadero_js) || !lesson.is_some_and(es_verdadero_js) {
        return Respuesta::Error("set_preference: trigger y lesson son obligatorios".to_string());
    }
    let (Some(Valor::Texto(trigger)), Some(Valor::Texto(lesson))) = (trigger, lesson) else {
        let campo = if trigger.and_then(Valor::como_texto).is_none() {
            "trigger"
        } else {
            "lesson"
        };
        return Respuesta::Error(format!("set_preference: {}", debe_ser_texto(campo)));
    };
    match guardar(cx.base, trigger, lesson) {
        Ok(g) => {
            cx.efectos.espejo = Some(g.conjunto);
            let verbo = if g.creada { "creada" } else { "actualizada" };
            Respuesta::Texto(format!(
                "✅ Preferencia #{} {verbo}.

🎯 Trigger: {trigger}
📝 Lesson:  {lesson}",
                g.id
            ))
        }
        Err(e) => Respuesta::Error(format!("set_preference: {}", e.mensaje_cliente())),
    }
}

/// Lo que dejó [`guardar`].
pub struct Guardada {
    /// Id de la preferencia (nuevo, o el de la idéntica que ya existía).
    pub id: IdMemoria,
    /// `false` si ya existía idéntica y solo se tocó (upsert idempotente, no es un error).
    pub creada: bool,
    /// El conjunto tras el cambio, leído en la MISMA transacción: lo que debe volcar el espejo.
    pub conjunto: Conjunto,
}

/// Crea la preferencia o, si ya existe idéntica, la toca (sube en el orden). El texto ya viene
/// validado por quien llama (cada superficie tiene su regla de «obligatorio»).
///
/// # Errors
/// El del almacén.
pub fn guardar<B: Base>(base: &B, trigger: &str, lesson: &str) -> Result<Guardada, ErrorAlmacen> {
    base.con(|a| {
        a.escribir(|t| {
            let r = guardar_preferencia(t, trigger, lesson)?;
            Ok(Guardada {
                id: r.id,
                creada: r.creada,
                conjunto: leer_conjunto(&t.lectura())?,
            })
        })
    })
}

/// El id de `edit_preference`/`delete_preference`, o el error. `None` dentro: número sin fila.
fn id_de(args: &Valor, herramienta: &str) -> Result<Option<IdMemoria>, Respuesta> {
    match id_obligatorio(args.campo("id")) {
        IdObligatorio::Falta => Err(Respuesta::Error(format!(
            "{herramienta}: id es obligatorio"
        ))),
        IdObligatorio::NoEsNumero => Err(Respuesta::Error(format!(
            "{herramienta}: {}",
            debe_ser_numero("id")
        ))),
        IdObligatorio::SinFila => Ok(None),
        IdObligatorio::Id(id) => Ok(Some(id)),
    }
}

/// La preferencia `id` (`getById` + `isPreference`), o el error de `verbo` (`editar`/`eliminar`).
fn exigir_preferencia(
    l: &Lectura<'_>,
    id: Option<IdMemoria>,
    verbo: &str,
) -> Result<(IdMemoria, String, String), ErrorAlmacen> {
    let error = || {
        ErrorAlmacen::regla(format!(
            "Solo se pueden {verbo} preferencias (type=\"preference\")"
        ))
    };
    let id = id.ok_or_else(error)?;
    match por_id_ligera(l, id)? {
        Some(m) if m.tipo.as_deref() == Some("preference") => Ok((id, m.trigger, m.lesson)),
        _ => Err(error()),
    }
}

/// Un campo propuesto por `edit_preference`: ausente no cambia; presente y distinto del actual es
/// un cambio, que debe ser texto no vacío tras recortar.
fn cambio(
    propuesto: Option<&Valor>,
    actual: &str,
    nombre: &str,
) -> Result<Option<String>, ErrorAlmacen> {
    match propuesto {
        None => Ok(None),
        Some(Valor::Texto(t)) if t == actual => Ok(None),
        Some(Valor::Texto(t)) if !recortar_js(t).is_empty() => Ok(Some(t.clone())),
        Some(_) => Err(ErrorAlmacen::regla(format!("edit: {nombre}"))),
    }
}

/// Qué hizo [`editar`] dentro de su transacción.
pub struct Edicion {
    /// Id de la preferencia editada.
    pub id: IdMemoria,
    /// Campos realmente cambiados (`trigger`, `lesson`), en ese orden. Vacío: sin cambios efectivos.
    pub campos: Vec<&'static str>,
    /// El conjunto tras el cambio (solo si lo hubo: un `edit` sin cambios no toca el espejo).
    pub espejo: Option<Conjunto>,
    /// La preferencia tal como queda, si sigue activa.
    pub final_: Option<Entrada>,
}

/// Por qué falla [`editar`]: la regla de «al menos un campo» es del núcleo, pero su TEXTO es de
/// cada superficie (Node la decía con prefijos distintos en la herramienta y en el REST).
pub enum ErrorEdicion {
    /// No se propuso ni `trigger` ni `lesson`.
    SinCampos,
    /// Fallo del almacén o de una regla de dominio (gate de preferencia, campo vacío).
    Almacen(ErrorAlmacen),
}

impl From<ErrorAlmacen> for ErrorEdicion {
    fn from(e: ErrorAlmacen) -> Self {
        ErrorEdicion::Almacen(e)
    }
}

/// Edita una preferencia EN SU SITIO (mismo id) y devuelve lo hecho. Solo se toca lo presente y
/// realmente distinto del valor actual (sin cambios efectivos no se escribe nada, ni el espejo).
/// `id` es `None` si el que llegó no corresponde a ninguna fila posible.
///
/// # Errors
/// [`ErrorEdicion::SinCampos`] sin `trigger` ni `lesson`; el gate «solo preferencias» y los campos
/// vacíos, como [`ErrorEdicion::Almacen`].
pub fn editar<B: Base>(
    base: &B,
    id: Option<IdMemoria>,
    trigger: Option<&Valor>,
    lesson: Option<&Valor>,
) -> Result<Edicion, ErrorEdicion> {
    if trigger.is_none() && lesson.is_none() {
        return Err(ErrorEdicion::SinCampos);
    }
    Ok(base.con(|a| {
        a.escribir(|t| {
            let (id, actual_t, actual_l) = exigir_preferencia(&t.lectura(), id, "editar")?;
            let nuevo_t = cambio(trigger, &actual_t, "el trigger no puede quedar vacío")?;
            let nuevo_l = cambio(lesson, &actual_l, "la lesson no puede quedar vacía")?;
            let mut campos = Vec::new();
            if nuevo_t.is_some() {
                campos.push("trigger");
            }
            if nuevo_l.is_some() {
                campos.push("lesson");
            }
            let espejo = if campos.is_empty() {
                None
            } else {
                let editables = CamposEditables {
                    trigger: nuevo_t.map(Some),
                    lesson: nuevo_l.map(Some),
                    ..Default::default()
                };
                cambiar(t, id, &editables, None, None)?;
                Some(leer_conjunto(&t.lectura())?)
            };
            let lista = match &espejo {
                Some(c) => c.clone(),
                None => leer_conjunto(&t.lectura())?,
            };
            Ok(Edicion {
                id,
                campos,
                espejo,
                final_: lista.entradas.into_iter().find(|p| p.id == id),
            })
        })
    })?)
}

/// `edit_preference`: edita en su sitio y responde con el estado FINAL para que el usuario lo
/// verifique.
pub fn edit_preference<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let fallo = |m: String| Respuesta::Error(format!("edit_preference: {m}"));
    let id = match id_de(args, "edit_preference") {
        Ok(id) => id,
        Err(r) => return r,
    };
    let e = match editar(cx.base, id, args.campo("trigger"), args.campo("lesson")) {
        Ok(e) => e,
        Err(ErrorEdicion::SinCampos) => {
            return fallo("se requiere al menos trigger o lesson".to_string())
        }
        Err(ErrorEdicion::Almacen(e)) => return fallo(e.mensaje_cliente()),
    };
    let id_txt = e.id;
    let cabecera = if e.espejo.is_some() {
        format!(
            "✅ Preferencia #{id_txt} editada (campos: {}).",
            e.campos.join(", ")
        )
    } else {
        format!(
            "ℹ️ Preferencia #{id_txt} sin cambios (los valores propuestos coinciden con los actuales)."
        )
    };
    let (t, l) = e
        .final_
        .map_or(("(?)".to_string(), "(?)".to_string()), |p| {
            (p.trigger, p.lesson)
        });
    cx.efectos.espejo = e.espejo;
    Respuesta::Texto(format!(
        "{cabecera}

🎯 Trigger: {t}
📝 Lesson:  {l}"
    ))
}

/// Borra una preferencia (físico e irreversible) tras comprobar que lo es, y devuelve si borró y
/// el conjunto que queda (lo que debe volcar el espejo). `id` es `None` si el que llegó no
/// corresponde a ninguna fila posible.
///
/// # Errors
/// El gate «solo preferencias» y los del almacén.
pub fn eliminar<B: Base>(
    base: &B,
    id: Option<IdMemoria>,
) -> Result<(bool, Conjunto), ErrorAlmacen> {
    base.con(|a| {
        a.escribir(|t| {
            let (id, _, _) = exigir_preferencia(&t.lectura(), id, "eliminar")?;
            let borrada = borrar(t, id)?;
            Ok((borrada, leer_conjunto(&t.lectura())?))
        })
    })
}

/// `delete_preference`: borra la preferencia; responde `{id, deleted: true}` con el id tal cual.
pub fn delete_preference<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let id = match id_de(args, "delete_preference") {
        Ok(id) => id,
        Err(r) => return r,
    };
    match eliminar(cx.base, id) {
        Ok((_, conjunto)) => {
            cx.efectos.espejo = Some(conjunto);
            Respuesta::Json(objeto([
                ("id", args.campo("id").cloned().unwrap_or(Valor::Nulo)),
                ("deleted", Valor::Booleano(true)),
            ]))
        }
        Err(e) => Respuesta::Error(format!("delete_preference: {}", e.mensaje_cliente())),
    }
}
