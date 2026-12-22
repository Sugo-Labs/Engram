//! Los métodos `admin.*` que alimentan el panel de la extensión: `admin.snapshot`, `admin.list`,
//! `admin.share`, `admin.serves` y `admin.spark` (contrato §4.3, `_snapshotAdmin`/`_listAdmin`/
//! `_shareAdmin`/`_servesAdmin` de `servidor.js`; `admin.spark` no tiene gemelo en Node).
//!
//! Aquí solo se COMPONEN dueños que ya existen: los agregados y el listado, de
//! [`crate::almacen::estadisticas`]; la traza y la visibilidad de la colmena, de
//! [`crate::almacen::colmena`]; las pendientes, las preferencias y el handoff, del almacén; la
//! proyección de una fila de listado, de [`crate::listado`]; el plazo del handoff, del entorno de
//! las herramientas. Ningún método toca SQL ni recalcula una regla de esos dueños.
//!
//! Lectura en un solo tramo del cerrojo del almacén y proyección FUERA de él (nada de esto
//! embebe, pero la proyección puede fallar con una fecha corrupta y no debe retener el cerrojo).
//!
//! Errores (el router de Node): lo que lanza el dominio (`setVisibility`) viaja como `internal` con
//! su mensaje; el panel enseña ese texto tal cual.
//!
//! Puerta pública: [`snapshot`], [`list`], [`share`], [`serves`], [`spark`].

use crate::almacen::colmena::{
    actividad, contar_entregas_de, fijar_visibilidad_js, listar_entregas, ActividadColmena,
    CambioDeVisibilidad,
};
use crate::almacen::estadisticas::{
    conteo_de_compartidas, estadisticas, listar_memorias, Compartidas, FilaListado, FiltrosListado,
};
use crate::almacen::memorias::por_id;
use crate::almacen::pendientes::{handoff::leer_handoff, listar_pendientes};
use crate::almacen::preferencias::{leer_conjunto_fechado, nombre_visible};
use crate::almacen::{IdMemoria, Lectura};
use crate::compat_js::{a_numero_js, ahora_ms, es_entero_js};
use crate::config::Config;
use crate::demonio::metodos::preferencias::capas_a_json;
use crate::demonio::reparto::{Peticion, Resultado};
use crate::error::{ErrorAlmacen, ErrorTuberia};
use crate::herramientas::entorno::ttl_handoff_ms;
use crate::herramientas::Base;
use crate::json::{objeto, Valor};
use crate::listado::proyectar_fila_de_listado;
use std::collections::BTreeMap;

/// Sparks recientes del snapshot si el cliente no pide otra cantidad.
const RECIENTES_POR_DEFECTO: f64 = 10.0;
/// Filas de una página de `admin.list` si el cliente no pide otra cantidad.
const PAGINA_POR_DEFECTO: f64 = 50.0;
/// Tope del listado del sentinel `(sin topic)`: el filtro por topic vacío no existe en el SQL del
/// listado (`topic = ?` no casa NULL), así que se lista «todo» y se filtra y pagina aquí. Corpus de
/// cientos, no millones (el mismo razonamiento y el mismo número que Node).
const TOPE_SIN_TOPIC: f64 = 100_000.0;
/// El sentinel de la interfaz para los Sparks sin topic.
const SIN_TOPIC: &str = "(sin topic)";
/// Entregas recientes que enseña el grupo «Colmena → Actividad».
const ACTIVIDAD_RECIENTE: i64 = 20;

/// `Number.isInteger(v) && v > cota_exclusiva_o_igual`: el entero que el cliente pidió, o nada. Un
/// texto numérico (`"5"`) no cuenta: la interfaz habla JSON tipado.
fn entero_desde(v: Option<&Valor>, minimo: f64) -> Option<f64> {
    match v {
        Some(Valor::Numero(n)) if es_entero_js(*n) && *n >= minimo => Some(*n),
        _ => None,
    }
}

/// Fallo interno con el texto que vería el cliente.
fn interno(e: ErrorAlmacen) -> ErrorTuberia {
    ErrorTuberia::Internal(e.mensaje_cliente())
}

/// Proyecta filas del listado al stub compacto de la interfaz (`projectListRow(m, false)`).
fn proyectar(filas: &[FilaListado]) -> Result<Vec<Valor>, ErrorTuberia> {
    filas
        .iter()
        .map(|f| {
            proyectar_fila_de_listado(&f.a_json(), false)
                .map_err(|e| ErrorTuberia::Internal(e.to_string()))
        })
        .collect()
}

/// Anota `hive_serves` en cada stub con UNA consulta agrupada (el badge «· N consultas hive»).
/// Los ids ausentes de la traza valen 0.
fn con_entregas(
    l: &Lectura<'_>,
    filas: &[FilaListado],
) -> Result<BTreeMap<IdMemoria, i64>, ErrorAlmacen> {
    let ids: Vec<IdMemoria> = filas
        .iter()
        .filter_map(|f| IdMemoria::nuevo(f.id).ok())
        .collect();
    contar_entregas_de(l, &ids)
}

/// Une los stubs con su contador de entregas.
fn anotar_entregas(
    filas: &[FilaListado],
    stubs: Vec<Valor>,
    cuentas: &BTreeMap<IdMemoria, i64>,
) -> Vec<Valor> {
    filas
        .iter()
        .zip(stubs)
        .map(|(f, stub)| {
            let n = IdMemoria::nuevo(f.id)
                .ok()
                .and_then(|id| cuentas.get(&id).copied())
                .unwrap_or(0);
            let Valor::Objeto(mut o) = stub else {
                return stub;
            };
            o.insertar("hive_serves", Valor::Numero(n as f64));
            Valor::Objeto(o)
        })
        .collect()
}

/// `admin.list`: página de Sparks (stub compacto con `visibility` y `hive_serves`), opcionalmente
/// por topic exacto, por visibilidad de colmena (`team`/`private`; otro valor se ignora) y con el
/// sentinel `(sin topic)`. Navegar NO toca `recall_count` (un SELECT).
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si falla la lectura en el almacén o la proyección de un Spark.
pub fn list(p: &Peticion) -> Resultado {
    listar(&p.estado.base, p.params)
}

/// Núcleo de [`list`] sobre cualquier base: lo ejecuta el demonio y la prueba diferencial.
pub(super) fn listar<B: Base>(base: &B, params: &Valor) -> Resultado {
    let topic = params.campo("topic").and_then(Valor::como_texto);
    let limite = entero_desde(params.campo("limit"), 1.0).unwrap_or(PAGINA_POR_DEFECTO);
    let desplazamiento = entero_desde(params.campo("offset"), 0.0).unwrap_or(0.0);
    let visibilidad = params
        .campo("visibility")
        .and_then(Valor::como_texto)
        .filter(|v| *v == "team" || *v == "private");
    let sin_topic = topic == Some(SIN_TOPIC);

    let (filas, cuentas) = base
        .con(|a| {
            a.leer(|l| {
                let filtros = if sin_topic {
                    FiltrosListado {
                        limite: Some(TOPE_SIN_TOPIC),
                        desplazamiento: Some(0.0),
                        visibility: visibilidad,
                        ..FiltrosListado::default()
                    }
                } else {
                    FiltrosListado {
                        limite: Some(limite),
                        desplazamiento: Some(desplazamiento),
                        topic,
                        visibility: visibilidad,
                        ..FiltrosListado::default()
                    }
                };
                let mut filas = listar_memorias(l, &filtros)?;
                if sin_topic {
                    // `!m.topic`: nulo o vacío. Se pagina DESPUÉS de filtrar, como Node.
                    filas.retain(|f| f.topic.as_deref().is_none_or(str::is_empty));
                    let desde = (desplazamiento as usize).min(filas.len());
                    let hasta = desde.saturating_add(limite as usize).min(filas.len());
                    filas = filas[desde..hasta].to_vec();
                }
                let cuentas = con_entregas(l, &filas)?;
                Ok((filas, cuentas))
            })
        })
        .map_err(interno)?;
    let stubs = anotar_entregas(&filas, proyectar(&filas)?, &cuentas);
    Ok(objeto([("sparks", Valor::Lista(stubs))]))
}

/// `admin.serves`: historial de entregas federadas de UN Spark; un `spark_id` que no sea entero
/// positivo da la lista vacía (no es un error: la interfaz pregunta por lo que tiene delante).
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si falla la lectura en el almacén.
pub fn serves(p: &Peticion) -> Resultado {
    entregas(&p.estado.base, p.params)
}

/// Núcleo de [`serves`].
pub(super) fn entregas<B: Base>(base: &B, params: &Valor) -> Resultado {
    // `Number(params?.spark_id)`: a diferencia de los límites del listado, aquí Node COERCIONA (un
    // `"7"` o un `[7]` valen 7; `null` y `""` valen 0 y quedan fuera); ausente es `NaN`.
    let numero = params.campo("spark_id").map_or(f64::NAN, a_numero_js);
    let Some(id) = IdMemoria::desde_js(numero).ok() else {
        return Ok(objeto([("serves", Valor::Lista(Vec::new()))]));
    };
    let entregas = base
        .con(|a| a.leer(|l| listar_entregas(l, id)))
        .map_err(interno)?;
    Ok(objeto([(
        "serves",
        Valor::Lista(entregas.iter().map(|e| e.a_json()).collect()),
    )]))
}

/// `admin.spark`: un Spark por su número, con TODOS los campos de la fila (`Memoria::a_json`, 38,
/// no `a_json_spark`: esa descarta `visibility`, que el panel de detalle pinta), como `{spark}`;
/// `{spark: null}` si no existe. Un `id` que no sea entero >= 1 se trata como un número que no
/// existe: es la misma tolerancia de `admin.serves`, porque la interfaz pregunta por lo que tiene
/// delante y el detalle abierto por número es el único camino para pintar un Spark.
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si falla la lectura en el almacén.
pub fn spark(p: &Peticion) -> Resultado {
    spark_por_id(&p.estado.base, p.params)
}

/// Núcleo de [`spark`].
pub(super) fn spark_por_id<B: Base>(base: &B, params: &Valor) -> Resultado {
    let Some(id) = entero_desde(params.campo("id"), 1.0).and_then(|n| IdMemoria::desde_js(n).ok())
    else {
        return Ok(objeto([("spark", Valor::Nulo)]));
    };
    let memoria = base.con(|a| a.leer(|l| por_id(l, id))).map_err(interno)?;
    Ok(objeto([(
        "spark",
        memoria.map_or(Valor::Nulo, |m| m.a_json()),
    )]))
}

/// `admin.share`: marca Sparks como `team` (compartir con la Colmena) o `private` (retirar) y
/// devuelve `{changed}`. La validación fail-closed es de
/// [`fijar_visibilidad_js`]; sus rechazos suben como `internal` con el texto de Node.
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si la validación rechaza los ids o la visibilidad, o falla la
/// escritura en el almacén.
pub fn share(p: &Peticion) -> Resultado {
    compartir(&p.estado.base, p.params)
}

/// Núcleo de [`share`].
pub(super) fn compartir<B: Base>(base: &B, params: &Valor) -> Resultado {
    let ids: &[Valor] = params
        .campo("ids")
        .and_then(Valor::como_lista)
        .unwrap_or(&[]);
    // Un destino que no es texto se rechaza igual que uno desconocido: el mensaje no lo cita.
    let destino = params
        .campo("visibility")
        .and_then(Valor::como_texto)
        .unwrap_or("");
    let r = cambiar_visibilidad(base, ids, destino)?;
    Ok(objeto([("changed", Valor::Numero(r.changes as f64))]))
}

/// El acto de compartir o retirar Sparks, con su resultado entero (`changes` y `requested`): UN
/// dueño para `admin.share` (que solo cuenta `changed`) y para las rutas `/mcp/share` y
/// `/mcp/unshare` del REST local (que devuelven ambos). Si cada uno lo hiciera por su cuenta, la
/// validación fail-closed de ids y destino podría divergir según por dónde entrase el cliente.
pub(in crate::demonio) fn cambiar_visibilidad<B: Base>(
    base: &B,
    ids: &[Valor],
    destino: &str,
) -> Result<CambioDeVisibilidad, ErrorTuberia> {
    base.con(|a| a.escribir(|t| fijar_visibilidad_js(t, ids, destino)))
        .map_err(interno)
}

/// Lo que lee el snapshot del almacén, todo de un tramo.
struct Lectas {
    estadisticas: Valor,
    recientes: Vec<FilaListado>,
    pendientes: Vec<Valor>,
    preferencias: Vec<Valor>,
    capas: Valor,
    handoff: Valor,
    compartidas: Compartidas,
    colmena: ActividadColmena,
}

/// Lee el snapshot. `ambito` filtra pendientes y handoff (`None`: todos, como el listado plano).
fn leer_snapshot(
    l: &Lectura<'_>,
    recientes: f64,
    ambito: Option<&str>,
    ahora: i64,
    ttl_handoff: f64,
) -> Result<Lectas, ErrorAlmacen> {
    // `verbose: true` para que `topics` venga ÍNTEGRO: la interfaz necesita TODOS (un topic fuera
    // del top-N no aparecería en el árbol y sus Sparks quedarían inaccesibles). Es un snapshot
    // para la interfaz local, no contexto de un modelo: el tamaño extra no penaliza.
    let estadisticas = estadisticas(l, true)?.a_json();
    let recientes = listar_memorias(
        l,
        &FiltrosListado {
            limite: Some(recientes),
            ..FiltrosListado::default()
        },
    )?;
    let pendientes = listar_pendientes(l, ambito, ahora)?
        .iter()
        .map(|f| f.a_json())
        .collect();
    // Filas planas con ids (`get_preferences` devuelve markdown): la interfaz edita y borra sin
    // parsear texto. Salen del dueño del conjunto, en su orden canónico y con la capa de cada una.
    let (conjunto, fechas) = leer_conjunto_fechado(l)?;
    let capas = capas_a_json(&conjunto.capas);
    let preferencias = conjunto
        .entradas
        .into_iter()
        .map(|e| {
            let f = fechas.get(&e.id);
            objeto([
                ("id", e.id.a_json()),
                (
                    "capa",
                    Valor::Texto(nombre_visible(e.capa.as_ref()).to_owned()),
                ),
                ("trigger", Valor::Texto(e.trigger)),
                ("lesson", Valor::Texto(e.lesson)),
                (
                    "created_at",
                    Valor::Numero(f.map_or(0, |f| f.creada_en) as f64),
                ),
                (
                    "updated_at",
                    Valor::Numero(f.map_or(0, |f| f.actualizada_en) as f64),
                ),
            ])
        })
        .collect();
    // Plazo blando del handoff: uno caducado cuenta como ausente (`now - updated_at > ttl`).
    let handoff = match leer_handoff(l, ambito)? {
        Some(h) if ahora.saturating_sub(h.updated_at) as f64 <= ttl_handoff => {
            let detalle = if !h.lesson.is_empty() && h.lesson != h.trigger {
                Valor::Texto(h.lesson)
            } else {
                Valor::Nulo
            };
            objeto([
                ("id", h.id.a_json()),
                ("resumen", Valor::Texto(h.trigger)),
                ("detalle", detalle),
                (
                    "project_scope",
                    h.project_scope.map_or(Valor::Nulo, Valor::Texto),
                ),
                ("updated_at", Valor::Numero(h.updated_at as f64)),
            ])
        }
        _ => Valor::Nulo,
    };
    Ok(Lectas {
        estadisticas,
        recientes,
        pendientes,
        preferencias,
        capas,
        handoff,
        compartidas: conteo_de_compartidas(l)?,
        colmena: actividad(l, Some(ACTIVIDAD_RECIENTE))?,
    })
}

/// `admin.snapshot`: la foto completa para el árbol de la extensión (estadísticas con todos los
/// topics, Sparks recientes, pendientes, preferencias y sus capas, handoff, recuento de compartición y
/// actividad federada). `recent_limit` (entero positivo, 10 por defecto) y `project_scope` (texto;
/// `null` o ausente = todos los proyectos).
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si falla la lectura en el almacén o la proyección de un Spark.
pub fn snapshot(p: &Peticion) -> Resultado {
    foto(
        &p.estado.base,
        p.params,
        &p.estado.opciones.config,
        ahora_ms(),
    )
}

/// Núcleo de [`snapshot`]: el instante y la configuración llegan de fuera (un solo `ahora`).
pub(super) fn foto<B: Base>(base: &B, params: &Valor, config: &Config, ahora: i64) -> Resultado {
    let recientes =
        entero_desde(params.campo("recent_limit"), 1.0).unwrap_or(RECIENTES_POR_DEFECTO);
    // `typeof === 'string' ? v : null`: la cadena vacía llega, pero `if (!projectScope)` de los
    // filtros la trata como «todas», igual que `listar_pendientes`.
    let ambito = params.campo("project_scope").and_then(Valor::como_texto);
    let ttl = ttl_handoff_ms(config);
    let l = base
        .con(|a| a.leer(|l| leer_snapshot(l, recientes, ambito, ahora, ttl)))
        .map_err(interno)?;
    let stubs = proyectar(&l.recientes)?;
    let topics = l
        .estadisticas
        .campo("topics")
        .cloned()
        .unwrap_or(Valor::Lista(Vec::new()));
    Ok(objeto([
        ("stats", l.estadisticas),
        ("topics", topics),
        ("sparksRecientes", Valor::Lista(stubs)),
        ("pendientes", Valor::Lista(l.pendientes)),
        ("preferencias", Valor::Lista(l.preferencias)),
        ("capas", l.capas),
        ("handoff", l.handoff),
        (
            "share",
            objeto([
                ("total", Valor::Numero(l.compartidas.total as f64)),
                ("team", Valor::Numero(l.compartidas.team as f64)),
                ("private", Valor::Numero(l.compartidas.private as f64)),
            ]),
        ),
        ("hive_activity", l.colmena.a_json()),
    ]))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::memorias::{alta, NuevaMemoria};
    use crate::almacen::pruebas_comunes::{almacen_vacio, vector_de_semilla, Carpeta};
    use crate::almacen::PERFIL_POR_DEFECTO;
    use std::sync::Mutex;

    /// Criterio 22: `admin.spark` trae todos los campos que pinta el detalle de la extensión
    /// (`visibility` incluida, que `a_json_spark` descarta) y `null` para un número que no existe.
    #[test]
    fn admin_spark_devuelve_la_fila_completa_y_null_si_no_existe() {
        let c = Carpeta::nueva();
        let mut a = almacen_vacio(&c);
        let m = NuevaMemoria {
            trigger: "disparador".into(),
            lesson: "lección".into(),
            evidence: Some("evidencia".into()),
            topic: Some("tema".into()),
            sector: Some("sector".into()),
            project_scope: Some("Proyecto".into()),
            visibility: Some("private".into()),
            importance: Some(0.7),
            vector: vector_de_semilla(1, PERFIL_POR_DEFECTO.dimension),
            ..NuevaMemoria::default()
        };
        let id = a.escribir(|t| alta(t, &m)).unwrap().id;
        let base = Mutex::new(a);
        let r = spark_por_id(&base, &objeto([("id", id.a_json())])).unwrap();
        let spark = r.campo("spark").unwrap();
        for campo in [
            "id",
            "trigger",
            "lesson",
            "evidence",
            "topic",
            "sector",
            "importance",
            "visibility",
            "project_scope",
            "recall_count",
            "useful_sum",
            "created_at",
            "updated_at",
            "last_recalled_at",
        ] {
            assert!(spark.campo(campo).is_some(), "falta {campo}");
        }
        assert_eq!(
            spark.campo("visibility"),
            Some(&Valor::Texto("private".into()))
        );
        assert_eq!(
            spark.campo("trigger"),
            Some(&Valor::Texto("disparador".into()))
        );
        for params in [
            objeto([("id", Valor::Numero(999.0))]),
            objeto([("id", Valor::Numero(0.0))]),
            objeto([("id", Valor::Numero(1.5))]),
            objeto([("id", Valor::Texto("1".into()))]),
            Valor::Nulo,
        ] {
            let r = spark_por_id(&base, &params).unwrap();
            assert_eq!(r.campo("spark"), Some(&Valor::Nulo), "{params:?}");
        }
    }
}
