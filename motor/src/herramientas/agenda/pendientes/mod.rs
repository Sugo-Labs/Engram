//! `pending`: memoria prospectiva (`handlePending` de Node y la clase `Pending` de `src/pending.js`).
//!
//! La lista es de todo el equipo (el usuario y cualquier modelo): cada pendiente dice quién lo apuntó
//! y quién lo cerró. Una intención diferida lleva su pista: por EVENTO (aflora por similitud de su
//! título, que se embebe), por CONDICIÓN (`when`, en lenguaje natural: la comprueba quien la lee),
//! DESPUÉS DE otro (`after`) o por HORA (`due_at`, y opcionalmente despierta la sesión con `wake`).
//! Sale de la lista por `done` (con su prueba) o `cancel`, nunca por tiempo, y se puede reabrir. Las
//! reglas de dominio (longitudes, pareja `cue_kind`/`due_at`, despertar solo con hora, repetidos,
//! círculos) son del almacén ([`crate::almacen::pendientes`]); el texto, de
//! [`crate::formato::agenda`]; cerrar, posponer y reabrir, de [`acciones`]; `list` y `review`, de
//! [`listas`]. Aquí se despacha la sub-operación, se convierten los argumentos con la semántica de
//! Node y se atienden `add` y `edit`.
//!
//! Tras cada cambio se pide rearmar el reloj de toques (`Efectos::rearmar_reloj`): la próxima hora
//! de despertar puede haber cambiado.
//!
//! Conversión de argumentos (la de Node, observable en los mensajes):
//! - `cue_kind`: `?? 'event'` en `add`; un no-texto llega al almacén como valor inválido y da su
//!   mensaje («cueKind debe ser…»).
//! - `due_at`: entero > 0 seguro para JS (≤ 2^53 − 1) o «presente pero inválido», que el almacén
//!   rechaza con su mensaje. Divergencia DH-3: Node aceptaba enteros más allá de 2^53 − 1.
//! - `action`/`detail`: en `add`, un `action` que no es texto da el mensaje del almacén y un
//!   `detail` que no es texto se ignora (como en Node); en `edit`, otro tipo es DH-1.
//! - `id`: [`id_obligatorio`].
//!
//! Respuesta (H1): `add` termina con la línea «📝 Detalle: …» y `edit` lleva `detail` en su JSON, con
//! lo que QUEDÓ guardado (releído en la misma escritura; `null`/sin línea si no hay detalle propio),
//! para que un detalle perdido o recortado se vea en el momento. Es divergencia deliberada con Node
//! (ver `diferencial::sin_lo_que_anade_pending`).
//!
//! Embeber: en `add` se embebe ANTES de validar (orden de Node); en `edit`, solo si cambia el título o
//! la condición y antes de escribir. El texto que se embebe lo decide
//! [`crate::almacen::pendientes::estado::texto_a_embeber`].
//!
//! Puerta pública: [`pending`] y, dentro del crate, [`acciones`].

pub(crate) mod acciones;
mod listas;

pub(crate) use listas::{las_que_no_tocan_al_final, CERRADOS_VISIBLES};

use self::acciones::una_linea;
use super::super::argumentos::{
    debe_ser_numero, debe_ser_texto, id_obligatorio, texto_opcional, IdObligatorio,
};
use super::super::contexto::{Base, Contexto};
use super::super::respuesta::Respuesta;
use crate::almacen::memorias::por_id_ligera;
use crate::almacen::modelo::TIPO_PENDIENTE;
use crate::almacen::pendientes::cadena::Dependiente;
use crate::almacen::pendientes::cierre::Cierre;
use crate::almacen::pendientes::estado::{
    self, anotar_revision, condicion_valida, texto_a_embeber, CambiosDeEstado, Espera,
};
use crate::almacen::pendientes::{
    actualizar_pendiente, insertar_si_no_hay_parecida, CambiosPendiente, NuevaPendiente, Parecido,
    ResultadoAlta,
};
use crate::almacen::{Espacio, IdMemoria, Lectura};
use crate::compat_js::{a_cadena_js, es_verdadero_js, fecha_corta_local, ENTERO_SEGURO_JS};
use crate::error::ErrorAlmacen;
use crate::formato::agenda::linea_de_siguientes;
use crate::json::{objeto, Valor};

/// Máximo de caracteres de cada dato de quién apunta o cierra.
const PROCEDENCIA_MAX: usize = 100;

/// Mensaje de Node cuando una fecha cae fuera del rango de JS (`RangeError`).
const FECHA_INVALIDA: &str = "Invalid time value";

/// `pending`. Nunca lanza.
pub fn pending<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let op = args.campo("op");
    match op.and_then(Valor::como_texto) {
        Some("add") => add(cx, args),
        Some("list") => listas::list(cx, args),
        Some("edit") => edit(cx, args),
        Some("done") => cerrar(cx, args, Cierre::Hecho),
        Some("cancel") => cerrar(cx, args, Cierre::Descartado),
        Some("snooze") => posponer(cx, args),
        Some("reopen") => reabrir(cx, args),
        Some("review") => listas::review(cx, args),
        _ => Respuesta::Error(format!(
            "pending: op desconocida «{}» (usa add|list|edit|done|cancel|snooze|reopen|review)",
            op.map_or_else(|| "undefined".to_string(), a_cadena_js)
        )),
    }
}

/// `due_at` presente: un entero > 0 que JS representa exacto, o un valor que el almacén rechaza
/// (0 no pasa su `> 0`, y con cue `event` cualquier valor presente es «no admite due_at»).
fn plazo(v: &Valor) -> i64 {
    match v {
        Valor::Numero(x) if *x > 0.0 && x.fract() == 0.0 && *x <= ENTERO_SEGURO_JS => *x as i64,
        _ => 0,
    }
}

/// El `cue_kind` dado: un no-texto es inválido para el almacén (su mensaje no cita el valor).
fn cue_dado(v: &Valor) -> &str {
    v.como_texto().unwrap_or("")
}

/// Un interruptor (`all`, `closed`, `force`).
fn marcado(args: &Valor, campo: &str) -> bool {
    args.campo(campo).is_some_and(es_verdadero_js)
}

/// `waits_for`: de quién depende el siguiente paso.
fn espera_dada(args: &Valor) -> Result<Option<Espera>, String> {
    match args.campo("waits_for") {
        None | Some(Valor::Nulo) => Ok(None),
        Some(v) => match v.como_texto() {
            Some("assistant") => Ok(Some(Espera::Asistente)),
            Some("user") => Ok(Some(Espera::Usuario)),
            _ => Err("`waits_for` debe ser \"assistant\" o \"user\"".to_string()),
        },
    }
}

/// Pide quitar el dato: `null`, también escrito como texto (hay programas que solo mandan texto).
fn quita(v: &Valor) -> bool {
    matches!(v, Valor::Nulo) || v.como_texto().is_some_and(|t| t.trim() == "null")
}

/// `when`: ausente no toca; `null` la quita.
fn condicion_dada(args: &Valor) -> Result<Option<Option<String>>, String> {
    match args.campo("when") {
        None => Ok(None),
        Some(v) if quita(v) => Ok(Some(None)),
        Some(Valor::Texto(t)) => condicion_valida(t)
            .map(|c| Some(Some(c)))
            .map_err(|m| format!("`when`: {m}")),
        Some(_) => Err(debe_ser_texto("when")),
    }
}

/// `after`: ausente no toca; `null` lo quita.
fn despues_dado(args: &Valor) -> Result<Option<Option<IdMemoria>>, String> {
    match args.campo("after") {
        None => Ok(None),
        Some(v) if quita(v) => Ok(Some(None)),
        v => match id_obligatorio(v) {
            IdObligatorio::Id(id) => Ok(Some(Some(id))),
            IdObligatorio::NoEsNumero | IdObligatorio::Falta => {
                Err("`after` debe ser el id de un pendiente vivo".to_string())
            }
            IdObligatorio::SinFila => {
                Err("`after`: no hay ningún pendiente vivo con ese id".to_string())
            }
        },
    }
}

/// Quién apunta o actúa: lo que diga la llamada o, si no, el programa que informó el canal.
struct Procedencia {
    cliente: Option<String>,
    modelo: Option<String>,
    version: Option<String>,
    proveedor: Option<String>,
}

impl Procedencia {
    fn de<B: Base>(cx: &Contexto<'_, B>, args: &Valor) -> Result<Self, String> {
        let dato = |campo: &str| {
            una_linea(
                texto_opcional(args, campo)?.as_deref(),
                campo,
                PROCEDENCIA_MAX,
            )
        };
        Ok(Procedencia {
            cliente: dato("generated_by_client")?.or_else(|| cx.origen.cliente.clone()),
            modelo: dato("generated_by_model")?,
            version: dato("generated_by_version")?,
            proveedor: dato("generated_by_provider")?,
        })
    }

    /// El nombre corto con el que firma.
    fn quien(&self) -> Option<&str> {
        self.cliente.as_deref().or(self.modelo.as_deref())
    }
}

/// Lo que piden igual `add` y `edit` sobre el estado del pendiente.
struct EstadoPedido {
    espera: Option<Espera>,
    condicion: Option<Option<String>>,
    despues_de: Option<Option<IdMemoria>>,
    procedencia: Procedencia,
}

impl EstadoPedido {
    fn de<B: Base>(cx: &Contexto<'_, B>, args: &Valor) -> Result<Self, String> {
        Ok(EstadoPedido {
            espera: espera_dada(args)?,
            condicion: condicion_dada(args)?,
            despues_de: despues_dado(args)?,
            procedencia: Procedencia::de(cx, args)?,
        })
    }
}

/// `add`: crea (o toca, si ya existe idéntica) una pendiente.
fn add<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let fallo = |m: &str| Respuesta::Error(format!("pending add: {m}"));
    let trigger = match args.campo("action") {
        None => return Respuesta::Error("pending add: `action` es obligatorio".to_string()),
        Some(v) if !crate::compat_js::es_verdadero_js(v) => {
            return Respuesta::Error("pending add: `action` es obligatorio".to_string())
        }
        Some(Valor::Texto(t)) => t.as_str(),
        // Un no-texto llega vacío al almacén, que da el mensaje de Node («trigger es obligatorio»).
        Some(_) => "",
    };
    let detalle = args.campo("detail").and_then(Valor::como_texto);
    let cue = match args.campo("cue_kind") {
        None | Some(Valor::Nulo) => "event",
        Some(v) => cue_dado(v),
    };
    let due = args.campo("due_at").filter(|v| !v.es_nulo()).map(plazo);
    let wake = args.campo("wake") == Some(&Valor::Booleano(true));
    let scope = cx.ambito.scope_de_llamada(args.campo("project_scope"), || {
        cx.entorno.ambito_local.clone()
    });
    let pedido = match EstadoPedido::de(cx, args) {
        Ok(p) => p,
        Err(m) => return fallo(&m),
    };
    let condicion = pedido.condicion.flatten();
    let vector_de = |texto: &str| {
        cx.documentos
            .vector_de_documento(texto)
            .map_err(|e| fallo(&e.to_string()))
    };
    let titulo = match vector_de(trigger) {
        Ok(v) => v,
        Err(r) => return r,
    };
    // Con condición hacen falta los dos vectores: el del título, para ver si se repite, y el que se
    // guarda, que lleva también la condición.
    let vector = match condicion.as_deref() {
        None => titulo.clone(),
        Some(c) => match vector_de(&texto_a_embeber(trigger, Some(c))) {
            Ok(v) => v,
            Err(r) => return r,
        },
    };
    let parecido = (!marcado(args, "force")).then_some(Parecido {
        titulo: &titulo,
        umbral: cx.entorno.umbral_duplicado,
    });
    let nueva = NuevaPendiente {
        trigger,
        lesson: detalle,
        cue_kind: cue,
        due_at: due,
        project_scope: scope.as_deref(),
        wake_origin: wake.then_some("usuario"),
        generated_by_model: pedido.procedencia.modelo.as_deref(),
        generated_by_client: pedido.procedencia.cliente.as_deref(),
        generated_by_version: pedido.procedencia.version.as_deref(),
        generated_by_provider: pedido.procedencia.proveedor.as_deref(),
        carpeta_origen: cx.origen.carpeta.as_deref(),
        espera: pedido.espera.unwrap_or_default(),
        condicion: condicion.as_deref(),
        despues_de: pedido.despues_de.flatten(),
        vector: &vector,
        ..Default::default()
    };
    // El detalle se relee en la misma escritura: lo que se enseña es lo que quedó guardado (el
    // almacén recorta, o lo sustituye por el trigger si venía en blanco), no lo que se mandó.
    let hecho = cx.base.con(|a| {
        a.escribir(|t| {
            let r = insertar_si_no_hay_parecida(t, &nueva, parecido)?;
            let guardado = match &r {
                ResultadoAlta::Hecha(r) => detalle_guardado(&t.lectura(), r.id)?,
                ResultadoAlta::Parecida(_) | ResultadoAlta::IgualConOtraCondicion(_) => None,
            };
            Ok((r, guardado))
        })
    });
    let (r, guardado) = match hecho {
        Ok((ResultadoAlta::Hecha(r), guardado)) => (r, guardado),
        Ok((ResultadoAlta::Parecida(c), _)) => {
            return Respuesta::Texto(format!(
                "📋 No se ha apuntado: ya hay uno parecido: #{} «{}». Si es el mismo, actualízalo con `edit`; si es otro, repite con `force: true`.",
                c.id, c.trigger
            ))
        }
        Ok((ResultadoAlta::IgualConOtraCondicion(id), _)) => {
            return Respuesta::Texto(format!(
                "📋 No se ha apuntado: #{id} ya dice lo mismo con otra condición. Cámbiasela con `edit` (`when`, `after`) o, si es otro encargo, ponle otro título."
            ))
        }
        Err(e) => return fallo(&e.mensaje_cliente()),
    };
    cx.efectos.rearmar_reloj = true;
    let verbo = if r.creada {
        "creada"
    } else {
        "ya existía (no se duplica)"
    };
    let plazo_txt = if cue == "time" {
        // El almacén solo acepta `time` con `due_at` dentro del rango de fechas de JS: el `None` es defensivo (la alta ya se habría rechazado antes de escribir).
        match due.and_then(|d| fecha_corta_local(d, cx.entorno.zona)) {
            Some(f) => format!("\n⏰ Vence: {f} (cue time)"),
            None => return fallo(FECHA_INVALIDA),
        }
    } else {
        "\n🔔 Cue: event (aflora por contexto)".to_string()
    };
    let despierta = if wake {
        "\n⏰ Despertará la sesión a su hora"
    } else {
        ""
    };
    // Causa raíz de H1: un detalle mal nombrado se perdía sin que la respuesta lo delatara. Mostrar
    // el guardado hace visible, de un vistazo, lo que de verdad quedó.
    let detalle_txt = guardado.map_or_else(String::new, |d| format!("\n📝 Detalle: {d}"));
    let condicion_txt = condicion.map_or_else(String::new, |c| format!("\n🔎 Cuando: {c}"));
    let despues_txt = pedido
        .despues_de
        .flatten()
        .map_or_else(String::new, |id| format!("\n⏭ Después de #{id}"));
    // La lista es de todos: quien apunta algo lo dice, para que nadie se lo encuentre de sorpresa.
    let aviso = if r.creada {
        "\n\nDíselo al usuario en una línea."
    } else {
        ""
    };
    Respuesta::Texto(format!(
        "📋 Pendiente #{} {verbo}.\n\n🎯 {trigger}{plazo_txt}{despierta}{condicion_txt}{despues_txt}{detalle_txt}{aviso}",
        r.id
    ))
}

/// El detalle propio de una pendiente: su `lesson` guardada si no es el trigger (sin detalle el
/// almacén guarda el trigger en su lugar, y repetirlo no enseña nada).
fn detalle_guardado(l: &Lectura<'_>, id: IdMemoria) -> Result<Option<String>, ErrorAlmacen> {
    Ok(por_id_ligera(l, id)?
        .filter(|m| m.lesson != m.trigger)
        .map(|m| m.lesson))
}

/// Mensaje de `#requireProspective`.
fn no_es_pendiente() -> ErrorAlmacen {
    ErrorAlmacen::regla(
        "No hay ningún pendiente abierto con ese id; si ya se cerró, se ve entre los cerrados",
    )
}

/// `#requireProspective`: la fila si es una pendiente; si no, [`no_es_pendiente`].
fn exigir_pendiente(
    l: &Lectura<'_>,
    id: Option<IdMemoria>,
) -> Result<(IdMemoria, String), ErrorAlmacen> {
    let Some(id) = id else {
        return Err(no_es_pendiente());
    };
    match por_id_ligera(l, id)? {
        Some(m) if m.tipo.as_deref() == Some(TIPO_PENDIENTE) => Ok((id, m.trigger)),
        _ => Err(no_es_pendiente()),
    }
}

/// El id de `edit`/`done`/`cancel`, o la respuesta de error. `None` dentro: un número sin fila.
fn id_de(args: &Valor, op: &str) -> Result<Option<IdMemoria>, Respuesta> {
    match id_obligatorio(args.campo("id")) {
        IdObligatorio::Falta => Err(Respuesta::Error(format!(
            "pending {op}: `id` es obligatorio"
        ))),
        IdObligatorio::NoEsNumero => Err(Respuesta::Error(format!(
            "pending {op}: {}",
            debe_ser_numero("id")
        ))),
        IdObligatorio::SinFila => Ok(None),
        IdObligatorio::Id(id) => Ok(Some(id)),
    }
}

/// Texto opcional de `edit`: ausente no toca; cualquier otro tipo, `null` incluido, es DH-1 (Node
/// lo escribía tal cual: un número acababa como texto `7.0` y un `null` reventaba en la columna NOT
/// NULL con el error de SQLite).
fn texto_de_edicion<'a>(args: &'a Valor, campo: &str) -> Result<Option<&'a str>, Respuesta> {
    match args.campo(campo) {
        None => Ok(None),
        Some(Valor::Texto(t)) => Ok(Some(t.as_str())),
        Some(_) => Err(Respuesta::Error(format!(
            "pending edit: {}",
            debe_ser_texto(campo)
        ))),
    }
}

/// `edit`: cambia en su sitio lo que se pase; responde `{id, updated, reembedded_trigger,
/// changed_fields}`.
fn edit<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let fallo = |m: &str| Respuesta::Error(format!("pending edit: {m}"));
    let id = match id_de(args, "edit") {
        Ok(id) => id,
        Err(r) => return r,
    };
    let (trigger, lesson) = match (
        texto_de_edicion(args, "action"),
        texto_de_edicion(args, "detail"),
    ) {
        (Ok(t), Ok(l)) => (t, l),
        (Err(r), _) | (_, Err(r)) => return r,
    };
    let cambios = CambiosPendiente {
        trigger,
        lesson,
        cue_kind: args.campo("cue_kind").map(cue_dado),
        // `null` quita el plazo; con cue `event` el almacén lo quita de todos modos.
        due_at: args
            .campo("due_at")
            .map(|v| (!v.es_nulo()).then(|| plazo(v))),
        wake_origin: args
            .campo("wake")
            .map(|v| (v == &Valor::Booleano(true)).then_some("usuario")),
    };
    let pedido = match EstadoPedido::de(cx, args) {
        Ok(p) => p,
        Err(m) => return fallo(&m),
    };
    let leer = |l: &Lectura<'_>| {
        let (id, titulo) = exigir_pendiente(l, id)?;
        Ok((id, titulo, estado::leer(l, id)?.condicion))
    };
    let previa = match cx.base.con(|a| a.leer(leer)) {
        Ok(p) => p,
        Err(e) => return fallo(&e.mensaje_cliente()),
    };
    let (id, titulo_actual, condicion_actual) = &previa;
    let id = *id;
    let texto_actual = texto_a_embeber(titulo_actual, condicion_actual.as_deref());
    let condicion = pedido
        .condicion
        .as_ref()
        .map_or(condicion_actual.as_deref(), Option::as_deref);
    let texto_nuevo = texto_a_embeber(trigger.unwrap_or(titulo_actual), condicion);
    let vector = if texto_nuevo == texto_actual {
        None
    } else {
        match cx.documentos.vector_de_documento(&texto_nuevo) {
            Ok(v) => Some(v),
            Err(e) => return fallo(&e.to_string()),
        }
    };
    let de_estado = CambiosDeEstado {
        quien: pedido.procedencia.quien(),
        carpeta: cx.origen.carpeta.as_deref(),
        espera: pedido.espera,
        condicion: pedido.condicion.as_ref().map(Option::as_deref),
        despues_de: pedido.despues_de,
    };
    let hecho = cx.base.con(|a| {
        a.escribir(|t| {
            // El vector sale de lo que se leyó antes de embeber: si otra sesión lo cambió entre
            // medias, guardarlo dejaría el pendiente con la pista de un texto que ya no es el suyo.
            if vector.is_some() && leer(&t.lectura())? != previa {
                return Err(ErrorAlmacen::regla(
                    "otra sesión lo acaba de cambiar; vuelve a leerlo y repite",
                ));
            }
            exigir_pendiente(&t.lectura(), Some(id))?;
            let mut r = actualizar_pendiente(t, id, &cambios, vector.as_deref())?;
            if let (Some(v), false) = (&vector, r.vector_cambiado) {
                t.poner_vector(Espacio::Trigger, id, v)?;
                r.vector_cambiado = true;
            }
            r.campos_cambiados
                .extend(anotar_revision(t, id, &de_estado)?);
            r.actualizada = !r.campos_cambiados.is_empty();
            Ok((r, detalle_guardado(&t.lectura(), id)?))
        })
    });
    let (r, guardado) = match hecho {
        Ok(r) => r,
        Err(e) => return fallo(&e.mensaje_cliente()),
    };
    cx.efectos.rearmar_reloj = true;
    Respuesta::Json(objeto([
        ("id", id.a_json()),
        ("updated", Valor::Booleano(r.actualizada)),
        ("reembedded_trigger", Valor::Booleano(r.vector_cambiado)),
        (
            "changed_fields",
            Valor::Lista(
                r.campos_cambiados
                    .iter()
                    .map(|c| Valor::Texto((*c).to_string()))
                    .collect(),
            ),
        ),
        // Lo que quedó guardado (ver `add`); `null` si no hay detalle propio.
        ("detail", guardado.map_or(Valor::Nulo, Valor::Texto)),
        // `updated: false` con solo el `id` no es un fallo: consta que se ha comprobado.
        ("reviewed", Valor::Booleano(true)),
    ]))
}

/// `done` y `cancel`: el pendiente sale de la lista y queda en el histórico. Si otro iba después de él,
/// la respuesta lo dice: es el momento de seguir.
fn cerrar<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor, como: Cierre) -> Respuesta {
    let op = match como {
        Cierre::Hecho => "done",
        Cierre::Descartado => "cancel",
    };
    let fallo = |m: &str| Respuesta::Error(format!("pending {op}: {m}"));
    let id = match id_de(args, op) {
        Ok(id) => id,
        Err(r) => return r,
    };
    let datos = texto_opcional(args, "proof").and_then(|p| Ok((p, Procedencia::de(cx, args)?)));
    let (prueba, procedencia) = match datos {
        Ok(d) => d,
        Err(m) => return fallo(&m),
    };
    let cerrado = acciones::cerrar(cx.base, id, como, prueba.as_deref(), procedencia.quien());
    let c = match cerrado {
        Ok(c) => c,
        Err(e) => return fallo(&e.mensaje_cliente()),
    };
    cx.efectos.rearmar_reloj = true;
    Respuesta::Texto(match como {
        Cierre::Hecho => format!(
            "✅ Pendiente #{} cumplida y cerrada: {}{}",
            c.id,
            c.titulo,
            siguientes("Ahora toca", &c.siguientes, "")
        ),
        Cierre::Descartado => format!(
            "🚫 Pendiente #{} cancelada (ya no procede): {}{}",
            c.id,
            c.titulo,
            siguientes(
                "Dependía de este",
                &c.siguientes,
                ". Decide si sigue teniendo sentido"
            )
        ),
    })
}

/// La línea de los que iban después de otro, o nada.
fn siguientes(rotulo: &str, filas: &[Dependiente], coletilla: &str) -> String {
    linea_de_siguientes(filas).map_or_else(String::new, |l| format!("\n{rotulo}: {l}{coletilla}."))
}

/// `snooze`: no se vuelve a decir hasta esa fecha.
fn posponer<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let fallo = |m: &str| Respuesta::Error(format!("pending snooze: {m}"));
    let id = match id_de(args, "snooze") {
        Ok(id) => id,
        Err(r) => return r,
    };
    let Some(hasta) = args.campo("until").filter(|v| !v.es_nulo()).map(plazo) else {
        return fallo("falta `until`: hasta cuándo (ms epoch)");
    };
    let procedencia = match Procedencia::de(cx, args) {
        Ok(p) => p,
        Err(m) => return fallo(&m),
    };
    let (id, titulo) = match acciones::posponer(cx.base, id, hasta, procedencia.quien()) {
        Ok(r) => r,
        Err(e) => return fallo(&e.mensaje_cliente()),
    };
    match fecha_corta_local(hasta, cx.entorno.zona) {
        Some(f) => Respuesta::Texto(format!("⏸ Pendiente #{id} pospuesta hasta {f}: {titulo}")),
        None => fallo(FECHA_INVALIDA),
    }
}

/// `reopen`: devuelve a la lista uno cerrado, con su id.
fn reabrir<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let fallo = |m: &str| Respuesta::Error(format!("pending reopen: {m}"));
    let id = match id_de(args, "reopen") {
        Ok(id) => id,
        Err(r) => return r,
    };
    let procedencia = match Procedencia::de(cx, args) {
        Ok(p) => p,
        Err(m) => return fallo(&m),
    };
    let r = match acciones::reabrir(cx.base, cx.documentos, id, procedencia.quien()) {
        Ok(r) => r,
        Err(e) => return fallo(&e.mensaje_cliente()),
    };
    cx.efectos.rearmar_reloj = true;
    Respuesta::Texto(format!(
        "↩️ Pendiente #{} otra vez en la lista: {}{}",
        r.id,
        r.titulo,
        siguientes("Vuelven a esperar a este", &r.siguientes, "")
    ))
}
