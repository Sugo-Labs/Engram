//! `remember`: captura de una memoria nueva (`handleRemember` + `indexMemory` de Node).
//!
//! Orquestación, sin reglas propias (cada una se pide a su dueño):
//! 1. Saneado de la fuga de serialización (`captura::saneado`), scope de la llamada (`Ambito`),
//!    trigger y lesson obligatorios.
//! 2. Argumentos convertidos una vez: topic normalizado (`vocabulario::topics`), ids de
//!    `supersedes` y `related_to` (existencia en el almacén), umbral de duplicado.
//! 3. Lint de calidad (`captura::lint`) salvo `force`.
//! 4. Vector del trigger (FUERA del almacén), casi duplicados y reuso de topic (lectura corta).
//! 5. Vector de la lesson y ancla del `evidence` (fuera del almacén).
//! 6. UNA transacción: alta, olfato de obsolescencia y supersesión o enlace de hermanas (vive,
//!    con la respuesta final, en `alta.rs`).
//!
//! Divergencia DH-2 (`MIGRACION.md`): en Node el alta y la supersesión iban en transacciones
//! separadas; si la supersesión fallaba (por ejemplo, la vieja ya estaba supersedida) la memoria
//! nueva QUEDABA guardada y la respuesta era un error. Aquí todo es una transacción: un error no
//! deja nada escrito.
//!
//! Puerta pública: [`remember`].

use super::super::argumentos::{
    debe_ser_numero, debe_ser_texto, entidades, id_js, texto_opcional, IdJs,
};
use super::super::contexto::{Base, Contexto};
use super::super::respuesta::Respuesta;
use super::alta::{escribir, rango, responder, Peticion};
use crate::almacen::memorias::{por_id_ligera, NuevaMemoria};
use crate::almacen::recuperacion::{candidatos_similares, topics_distintos, CandidatoSimilar};
use crate::almacen::IdMemoria;
use crate::captura::{extraer_ancla, revisar, sanear_carga_de_memoria};
use crate::compat_js::{a_cadena_js, minimo_js};
use crate::formato::captura::{casi_duplicadas, linea_fuga_saneada, lint_rechazado};
use crate::json::{numero_a_texto, Objeto, Valor};
use crate::vocabulario::topics::{normalizar_topic, resolver_ajuste_de_topic, AjusteDeTopic};
use std::collections::HashSet;

/// Vecinos que se miran para el dedup y el reuso de topic (`top_k: 5`).
const VECINOS_DEDUP: usize = 5;
/// Origen de una captura por MCP sin `origin` (6ª Mesa P0.6: la invoca el cliente-LLM).
const ORIGEN_POR_DEFECTO: &str = "captura-cliente-LLM";
/// Campos que pasan por el saneado (`sector` está retirado de la captura desde 3.18.0).
const CAMPOS_SANEADOS: [&str; 5] = ["trigger", "lesson", "evidence", "topic", "project_scope"];

/// `remember`. Nunca lanza: todo fallo es una [`Respuesta::Error`] con el texto de Node.
pub fn remember<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    let mut entrada = Objeto::new();
    for campo in CAMPOS_SANEADOS {
        if let Some(v) = args.campo(campo) {
            entrada.insertar(campo, v.clone());
        }
    }
    let saneado = sanear_carga_de_memoria(&Valor::Objeto(entrada));
    let limpio = |campo: &str| saneado.carga.campo(campo);
    let scope = cx
        .ambito
        .scope_de_llamada(limpio("project_scope"), || cx.entorno.ambito_local.clone());
    if saneado.reparada {
        cx.efectos
            .registro
            .push(linea_fuga_saneada(&saneado.recuperados));
    }
    let trigger = match limpio("trigger") {
        Some(Valor::Texto(t)) if !t.is_empty() => t.clone(),
        _ => {
            return Respuesta::Error(
                "remember: el parámetro `trigger` es obligatorio (string).".to_string(),
            )
        }
    };
    let lesson = match limpio("lesson") {
        Some(Valor::Texto(l)) if !l.is_empty() => l.clone(),
        _ => {
            return Respuesta::Error(
                "remember: el parámetro `lesson` es obligatorio (string).".to_string(),
            )
        }
    };
    let evidence = match limpio("evidence") {
        None | Some(Valor::Nulo) => None,
        Some(Valor::Texto(e)) => Some(e.clone()),
        Some(_) => return Respuesta::Error(format!("remember: {}", debe_ser_texto("evidence"))),
    };
    // `normalizeTopic(raw)`: `String(raw)` para lo que no sea `null`/ausente.
    let topic = match limpio("topic") {
        None | Some(Valor::Nulo) => None,
        Some(Valor::Texto(t)) => normalizar_topic(Some(t)),
        Some(otro) => normalizar_topic(Some(&a_cadena_js(otro))),
    };
    match peticion(
        cx,
        args,
        trigger,
        lesson,
        evidence,
        topic,
        scope,
        saneado.reparada,
    )
    .and_then(|p| capturar(cx, p))
    {
        Ok(r) => r,
        Err(e) => Respuesta::Error(format!("remember: {e}")),
    }
}

/// Convierte el resto de argumentos y valida las referencias (orden de `indexMemory`).
#[expect(
    clippy::too_many_arguments,
    reason = "son los campos ya saneados; agruparlos en otro tipo solo movería la lista"
)]
fn peticion<B: Base>(
    cx: &Contexto<'_, B>,
    args: &Valor,
    trigger: String,
    lesson: String,
    evidence: Option<String>,
    topic: Option<String>,
    scope: Option<String>,
    reparada: bool,
) -> Result<Peticion, String> {
    let texto = |campo: &str| texto_opcional(args, campo);
    let nueva = NuevaMemoria {
        trigger,
        lesson,
        evidence,
        topic,
        project_scope: scope,
        origin: Some(texto("origin")?.unwrap_or_else(|| ORIGEN_POR_DEFECTO.to_string())),
        generated_by_model: texto("generated_by_model")?,
        generated_by_client: texto("generated_by_client")?,
        generated_by_version: texto("generated_by_version")?,
        generated_by_provider: texto("generated_by_provider")?,
        entidades: entidades(args).unwrap_or_default(),
        ..NuevaMemoria::default()
    };
    let motivo = texto("supersede_reason")?;
    let umbral = match args.campo("similarity_threshold") {
        None | Some(Valor::Nulo) => cx.entorno.umbral_duplicado,
        Some(Valor::Numero(x)) => *x,
        Some(_) => return Err(debe_ser_numero("similarity_threshold")),
    };
    let supersedes = referencia(cx, args.campo("supersedes"), "supersedes")?;
    let relacionada = match args.campo("related_to") {
        None | Some(Valor::Nulo) => None,
        Some(v) => {
            if !matches!(id_js(Some(v)), IdJs::NoEntero) && supersedes.is_some() {
                return Err("indexMemory: related_to y supersedes son excluyentes — enlazar hermana O sustituir, no ambas".to_string());
            }
            referencia(cx, Some(v), "related_to")?
        }
    };
    Ok(Peticion {
        nueva,
        importancia: rango(args, "importance"),
        volatilidad: rango(args, "volatility"),
        supersedes,
        relacionada,
        force: args.campo("force") == Some(&Valor::Booleano(true)),
        umbral,
        motivo,
        reparada,
    })
}

/// `supersedes` o `related_to`: `null`/ausente es «ninguna»; si no, entero ≥ 1 que exista.
fn referencia<B: Base>(
    cx: &Contexto<'_, B>,
    v: Option<&Valor>,
    campo: &str,
) -> Result<Option<IdMemoria>, String> {
    let no_existe = |x: f64| {
        format!(
            "indexMemory: la memoria {campo}={} no existe",
            numero_a_texto(x)
        )
    };
    match v {
        None | Some(Valor::Nulo) => Ok(None),
        Some(v) => match id_js(Some(v)) {
            IdJs::NoEntero => Err(format!(
                "indexMemory: {campo} debe ser entero positivo o null"
            )),
            IdJs::Inexistente(x) => Err(no_existe(x)),
            IdJs::Valido(id) => {
                let existe = cx
                    .base
                    .con(|a| a.leer(|l| Ok(por_id_ligera(l, id)?.is_some())))
                    .map_err(|e| e.mensaje_cliente())?;
                if existe {
                    Ok(Some(id))
                } else {
                    Err(no_existe(id.valor() as f64))
                }
            }
        },
    }
}

/// Pasos 3 a 6 (ver la cabecera).
fn capturar<B: Base>(cx: &mut Contexto<'_, B>, mut p: Peticion) -> Result<Respuesta, String> {
    let n = &p.nueva;
    let mut avisos_lint = Vec::new();
    if !p.force {
        let lint = revisar(
            &n.trigger,
            &n.lesson,
            n.evidence.as_deref(),
            n.topic.as_deref(),
        );
        if !lint.errores.is_empty() {
            return Ok(Respuesta::Texto(lint_rechazado(&lint.errores)));
        }
        avisos_lint = lint.avisos;
    }
    let vector = cx
        .documentos
        .vector_de_documento(&n.trigger)
        .map_err(|e| e.to_string())?;

    let mut ajuste = None;
    if !p.force && p.relacionada.is_none() {
        let e = cx.entorno;
        let bajo = minimo_js(p.umbral, e.umbral_mismo_topic);
        let umbral_vecinos = if e.ajuste_topic {
            minimo_js(bajo, e.umbral_ajuste_topic)
        } else {
            bajo
        };
        let (vecinos, existentes) = cx
            .base
            .con(|a| {
                a.leer(|l| {
                    let vecinos = candidatos_similares(
                        l,
                        &vector,
                        VECINOS_DEDUP,
                        p.supersedes,
                        umbral_vecinos,
                    )?;
                    let votan = e.ajuste_topic
                        && vecinos.iter().any(|c| c.similitud >= e.umbral_ajuste_topic);
                    let existentes = if votan {
                        topics_distintos(l, true)?
                    } else {
                        Vec::new()
                    };
                    Ok((vecinos, existentes))
                })
            })
            .map_err(|e| e.mensaje_cliente())?;
        let topic = n.topic.as_deref();
        let marcadas: Vec<CandidatoSimilar> = vecinos
            .iter()
            .filter(|c| c.es_casi_duplicada(p.umbral, e.umbral_mismo_topic, topic))
            .cloned()
            .collect();
        if !marcadas.is_empty() {
            return Ok(Respuesta::Texto(casi_duplicadas(&marcadas, p.umbral)));
        }
        if e.ajuste_topic {
            let votos: Vec<Option<&str>> = vecinos
                .iter()
                .filter(|c| c.similitud >= e.umbral_ajuste_topic)
                .map(|c| c.topic.as_deref())
                .collect();
            if !votos.is_empty() {
                let conjunto: HashSet<String> = existentes.into_iter().collect();
                if let AjusteDeTopic::Ajusta { de, a } =
                    resolver_ajuste_de_topic(topic, &votos, &conjunto, e.quorum_ajuste_topic)
                {
                    ajuste = Some((de, a));
                }
            }
        }
    }
    if let Some((_, a)) = &ajuste {
        p.nueva.topic = Some(a.clone());
    }

    let vector_leccion = cx
        .documentos
        .vector_de_documento(&p.nueva.lesson)
        .map_err(|e| e.to_string())?;
    p.nueva.anchor = extraer_ancla(p.nueva.evidence.as_deref(), cx.existe);
    p.nueva.vector = vector;
    p.nueva.vector_leccion = Some(vector_leccion);
    let alta = escribir(cx, &p).map_err(|e| e.mensaje_cliente())?;
    Ok(Respuesta::Texto(responder(&p, alta, ajuste, &avisos_lint)))
}
