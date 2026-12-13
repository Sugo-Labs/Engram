//! La FIRMA de la cosecha: por cada id convierte según la propuesta y borra el Spark viejo (más su
//! cadena de supersede) en la MISMA transacción: o todo o nada. Las propuestas y la guarda del slot
//! son de [`super::deteccion`]; aquí solo se ejecutan.

use std::collections::hash_map::Entry;
use std::collections::HashMap;

use super::deteccion::{detectar, Correccion};
use super::perfil::LESSON_PENDIENTE_MAX;
use super::{Candidato, MotivoRetiro, Propuesta};
use crate::almacen::id::IdMemoria;
use crate::almacen::memorias::borrar;
use crate::almacen::pendientes::handoff::guardar_handoff;
use crate::almacen::pendientes::{insertar_pendiente, NuevaPendiente};
use crate::almacen::{Almacen, Transaccion};
use crate::compat_js::{cortar_utf16, longitud_utf16};
use crate::error::ErrorAlmacen;
use crate::herramientas::FuenteDeDocumento;
use crate::json::{objeto, Valor as Json};

/// Lo hecho con un id firmado.
#[derive(Debug, Clone, PartialEq)]
pub enum Resultado {
    /// Convertido en pendiente.
    Pendiente {
        /// Spark retirado.
        viejo: IdMemoria,
        /// Pendiente creada (o la existente si el hash ya estaba).
        nuevo: IdMemoria,
        /// Acción destilada.
        accion: String,
        /// Mención de fecha, si la había.
        pista_fecha: Option<String>,
        /// Eslabones históricos retirados en cascada.
        cadena: Vec<IdMemoria>,
    },
    /// Convertido en handoff.
    Handoff {
        /// Spark retirado.
        viejo: IdMemoria,
        /// Slot creado o pisado.
        nuevo: IdMemoria,
        /// Resumen del handoff.
        resumen: String,
        /// Eslabones históricos retirados en cascada.
        cadena: Vec<IdMemoria>,
    },
    /// Retirado sin insertar nada.
    Retirado {
        /// Spark retirado.
        viejo: IdMemoria,
        /// Por qué.
        motivo: MotivoRetiro,
        /// Eslabones históricos retirados en cascada.
        cadena: Vec<IdMemoria>,
    },
}

fn ids_json(ids: &[IdMemoria]) -> Json {
    Json::Lista(ids.iter().map(|i| i.a_json()).collect())
}

impl Resultado {
    /// La forma JSON de Node (`applied[]`), con las claves en su orden.
    pub fn a_json(&self) -> Json {
        match self {
            Resultado::Pendiente {
                viejo,
                nuevo,
                accion,
                pista_fecha,
                cadena,
            } => objeto([
                ("kind", Json::Texto("pending".to_owned())),
                ("oldId", viejo.a_json()),
                ("newId", nuevo.a_json()),
                ("action", Json::Texto(accion.clone())),
                (
                    "dateHint",
                    pista_fecha.clone().map_or(Json::Nulo, Json::Texto),
                ),
                ("chainRemoved", ids_json(cadena)),
            ]),
            Resultado::Handoff {
                viejo,
                nuevo,
                resumen,
                cadena,
            } => objeto([
                ("kind", Json::Texto("handoff".to_owned())),
                ("oldId", viejo.a_json()),
                ("newId", nuevo.a_json()),
                ("resumen", Json::Texto(resumen.clone())),
                ("chainRemoved", ids_json(cadena)),
            ]),
            Resultado::Retirado {
                viejo,
                motivo,
                cadena,
            } => objeto([
                ("kind", Json::Texto("retire".to_owned())),
                ("oldId", viejo.a_json()),
                ("reason", Json::Texto(motivo.etiqueta().to_owned())),
                ("chainRemoved", ids_json(cadena)),
            ]),
        }
    }
}

/// Firma `ids`: valida que TODOS sigan siendo candidatos vigentes (si uno no vale aborta el lote
/// entero antes de tocar nada: no se convierte medio lote sobre una firma equivocada), embebe fuera
/// de la transacción SOLO las pendientes (los handoff no llevan vector) y aplica todo en una
/// transacción.
///
/// Por candidato se borra PRIMERO (predecesoras, las más profundas antes, y luego la cabeza) y se
/// inserta DESPUÉS. Causa raíz del orden: si la acción destilada y la lesson igualan al trigger y
/// la lesson del Spark viejo, el `content_hash` de la conversión coincide con el de la fila aún
/// viva; insertar antes reencontraría esa fila por hash, devolvería su id sin insertar, y al
/// borrarla después no quedaría nada. Y borrar predecesoras antes de la cabeza es el único orden
/// seguro con la clave ajena `superseded_by` (se retira la cadena entera: el dueño firmó que esto
/// no es memoria).
///
/// El plan se detecta fuera de la transacción (embeber no debe retener el cerrojo de escritura) y
/// se vuelve a detectar DENTRO antes de borrar nada: ver `revalidar_plan`.
///
/// # Errors
/// Un id que no es candidato vigente (mensaje de Node), un plan que cambió mientras se embebía,
/// un fallo del embebedor o del almacén; en todos los casos la base queda intacta.
pub fn aplicar(
    almacen: &mut Almacen,
    ids: &[i64],
    ahora: i64,
    ttl_ms: f64,
    correcciones: &HashMap<i64, Correccion>,
    documentos: &dyn FuenteDeDocumento,
) -> Result<Vec<Resultado>, ErrorAlmacen> {
    let candidatos = almacen.leer(|l| detectar(l, ahora, ttl_ms, correcciones))?;
    let mut plan: Vec<&Candidato> = Vec::with_capacity(ids.len());
    for id in ids {
        let c = candidatos.iter().find(|c| c.id.valor() == *id).ok_or_else(|| {
            ErrorAlmacen::regla(format!(
                "--apply: #{id} no es un candidato de cosecha vigente (¿ya convertido, supersedido o descartado?)"
            ))
        })?;
        plan.push(c);
    }
    // Vectores por id del Spark viejo (el mismo id puede aparecer dos veces en el lote; Node lo
    // trataba como dos entradas del plan y la segunda ya no encontraba la fila: aquí igual).
    let mut vectores: HashMap<i64, Vec<f32>> = HashMap::new();
    for c in &plan {
        if let Propuesta::Pendiente(p) = &c.propuesta {
            if let Entry::Vacant(hueco) = vectores.entry(c.id.valor()) {
                let v = documentos
                    .vector_de_documento(&p.accion)
                    .map_err(|e| ErrorAlmacen::regla(e.to_string()))?;
                hueco.insert(v);
            }
        }
    }
    almacen.escribir(|t| {
        revalidar_plan(t, &plan, ahora, ttl_ms, correcciones)?;
        let mut resultados = Vec::with_capacity(plan.len());
        for c in &plan {
            for eslabon in &c.cadena {
                borrar(t, *eslabon)?;
            }
            borrar(t, c.id)?;
            let cadena = c.cadena.clone();
            resultados.push(match &c.propuesta {
                Propuesta::Pendiente(p) => {
                    // Un handoff típico excede las 500 de `insertPendingSync` y, al ir el lote en
                    // una sola transacción, un candidato largo abortaba el apply ENTERO. La elipsis
                    // cuenta 1: 499 + «…» = 500 exactos.
                    let leccion = if longitud_utf16(&c.lesson) > LESSON_PENDIENTE_MAX {
                        format!("{}…", cortar_utf16(&c.lesson, 0, LESSON_PENDIENTE_MAX - 1))
                    } else {
                        c.lesson.clone()
                    };
                    let vector = vectores.get(&c.id.valor()).map_or(&[][..], Vec::as_slice);
                    let r = insertar_pendiente(
                        t,
                        &NuevaPendiente {
                            trigger: &p.accion,
                            lesson: Some(&leccion),
                            // Nunca `time` sin ms: el plazo lo pone el dueño con `pending edit`.
                            cue_kind: "event",
                            project_scope: p.ambito.as_deref(),
                            vector,
                            ..NuevaPendiente::default()
                        },
                    )?;
                    Resultado::Pendiente {
                        viejo: c.id,
                        nuevo: r.id,
                        accion: p.accion.clone(),
                        pista_fecha: p.pista_fecha.clone(),
                        cadena,
                    }
                }
                Propuesta::Handoff(p) => {
                    // Último en escribir gana: si el proyecto tiene un handoff vivo MÁS VIEJO lo
                    // pisa (la guarda del slot ya descartó que sea más nuevo).
                    let r = guardar_handoff(t, &p.resumen, Some(&p.detalle), p.ambito.as_deref())?;
                    Resultado::Handoff {
                        viejo: c.id,
                        nuevo: r.id,
                        resumen: p.resumen.clone(),
                        cadena,
                    }
                }
                Propuesta::Retirar(p) => Resultado::Retirado {
                    viejo: c.id,
                    motivo: p.motivo,
                    cadena,
                },
            });
        }
        Ok(resultados)
    })
}

/// Repite la detección dentro de la transacción de escritura y exige que cada candidato firmado
/// siga EXACTAMENTE igual (id, ficha, cadena de supersede y propuesta).
///
/// CAUSA RAÍZ (auditoría 09/12, M4-05): la detección se hacía en una lectura suelta, se embebía
/// fuera de transacción y luego se borraban físicamente `c.cadena` y `c.id` sin volver a mirar.
/// Otro proceso (el demonio, otra orden) podía en ese hueco supersedir el Spark, añadirle una
/// predecesora, cambiar su texto o rellenar el slot del handoff: se borraba una cadena que ya no
/// era la firmada, o se convertía con un vector de una acción que ya no era la suya. Si el plan
/// cambió se aborta el lote entero (no se aplica medio plan ni otro plan): el dueño vuelve a
/// mirar y a firmar.
fn revalidar_plan(
    t: &mut Transaccion<'_>,
    plan: &[&Candidato],
    ahora: i64,
    ttl_ms: f64,
    correcciones: &HashMap<i64, Correccion>,
) -> Result<(), ErrorAlmacen> {
    let vigentes = detectar(&t.lectura(), ahora, ttl_ms, correcciones)?;
    for c in plan {
        if vigentes.iter().find(|v| v.id == c.id) != Some(*c) {
            return Err(ErrorAlmacen::regla(format!(
                "--apply: #{} cambió mientras se preparaba la cosecha; vuelve a revisarla antes de firmar",
                c.id
            )));
        }
    }
    Ok(())
}
