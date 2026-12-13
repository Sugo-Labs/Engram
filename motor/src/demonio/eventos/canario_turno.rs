//! La telemetría de sombra del turno (`ejecutarCanary` de Node): un recall que NO se sirve al agente
//! (el corpus es PULL) y deja una línea en el registro del canario para el juez continuo. Es el
//! ÚNICO paso del hook de turno que embebe.
//!
//! Por qué comparte tubería con la herramienta `recall` (`recuperar_con_vector`, `brazo`,
//! `entrelazar_brazos`): el canario mide lo mismo que el agente recibe; si armara los brazos o
//! intercalara por su cuenta, el juez compararía listas fabricadas con reglas distintas.
//!
//! Reglas de Node que se conservan:
//! - Con el registro apagado (`ENGRAM_HOOK_LOG=0|off`) ni siquiera se embebe.
//! - Umbral ORGÁNICO del backend activo salvo override explícito por entorno: bajo el embebedor
//!   actual el umbral de la escala vieja es inalcanzable y el canario no mediría nada.
//! - `expand_semantic` va SIEMPRE encendido aquí (modo sombra: mide vecinos cross-domain sin
//!   afectar el recall bajo demanda; los primarios son idénticos).
//! - Con un experimento activo se intercalan sus dos brazos por team-draft; la profundidad
//!   automática se toma del brazo A (el statu quo).
//! - El lazo de auto-profundidad se dispara aquí, gated por un TTL de 24 h (ver `afinar_si_toca`).
//! - Mejor esfuerzo: un fallo se anota y no rompe el turno.
//!
//! Puerta pública: [`registrar_turno`].

use super::EntornoEvento;
use crate::almacen::{experimentos, meta};
use crate::catalogo::diales::resolver;
use crate::compat_js::{analizar_entero_js, iso_desde_ms, redondear_js};
use crate::herramientas::contexto::Base;
use crate::herramientas::recall::comun::{brazo, entrelazar_brazos, recuperar_con_vector};
use crate::hooks::canario::{anexar, huella_de_consulta};
use crate::json::{objeto, Objeto, Valor};
use crate::recall::anclajes::{backend_activo, diales_del_hook};
use crate::recall::respuesta::FilaRecall;
use crate::recall::OpcionesRecall;

/// Clave del último disparo del lazo de auto-profundidad en la tabla de metadatos.
const CLAVE_AFINADO: &str = "auto_depth_tuned_at";
/// Plazo entre disparos del lazo (24 h).
const TTL_AFINADO_MS: i64 = 24 * 60 * 60 * 1000;
/// Candidatos que pide el canario.
const TOP_K: f64 = 10.0;

/// `Math.round(x * 1000) / 1000`, o `null` si no hay número.
fn r3(x: Option<f64>) -> Valor {
    x.map_or(Valor::Nulo, |v| {
        Valor::Numero(redondear_js(v * 1000.0) / 1000.0)
    })
}

/// Opciones base del canario: la config canónica del hook con el umbral orgánico del backend si el
/// entorno no lo fija. `Err` con el mensaje si la config del hook es inválida.
fn opciones_base<B: Base>(e: &EntornoEvento<'_, B>, consulta: &str) -> Result<Objeto, String> {
    let canonica =
        resolver(|k| e.config.texto(k).map(str::to_string)).map_err(|x| x.to_string())?;
    // El orgánico manda si el umbral del `.env` falta o el catálogo no lo admite (D-731).
    let umbral = match (
        e.config.numero("MCP_MEMORY_HOOK_THRESHOLD"),
        diales_del_hook(e.config, &crate::rutas::datos_de(e.raiz)),
    ) {
        (None, Some(organicos)) => Valor::Numero(organicos.umbral),
        _ => canonica
            .obtener("threshold")
            .cloned()
            .unwrap_or(Valor::Nulo),
    };
    let mut o = Objeto::new();
    o.insertar("top_k", Valor::Numero(TOP_K));
    o.insertar("threshold", umbral);
    o.insertar(
        "rrf",
        canonica
            .obtener("use_rrf")
            .cloned()
            .unwrap_or(Valor::Booleano(false)),
    );
    o.insertar("query_text", Valor::Texto(consulta.to_string()));
    o.insertar(
        "expand_entities",
        canonica
            .obtener("expand_entities")
            .cloned()
            .unwrap_or(Valor::Booleano(false)),
    );
    o.insertar("expand_semantic", Valor::Booleano(true));
    Ok(o)
}

/// La fila de un candidato en la línea del registro (`injected[]`).
fn candidato(f: &FilaRecall) -> Valor {
    let bridge = match &f.puente {
        Some(crate::recall::expansion::Puente::Entidad { entidad, .. }) => {
            Valor::Texto(entidad.clone())
        }
        _ => Valor::Nulo,
    };
    objeto([
        ("id", Valor::Numero(f.memoria.id.valor() as f64)),
        ("sim", r3(f.similitud)),
        ("score", r3(f.puntuacion)),
        (
            "topic",
            f.memoria.topic.clone().map_or(Valor::Nulo, Valor::Texto),
        ),
        ("boosted", Valor::Booleano(f.reforzado)),
        (
            "reached_by",
            f.alcance
                .map_or(Valor::Nulo, |a| Valor::Texto(a.to_string())),
        ),
        ("bridge_entity", bridge),
        (
            "in_primary_topk",
            f.en_top_k_primario.map_or(Valor::Nulo, Valor::Booleano),
        ),
    ])
}

/// Hace el recall de sombra del turno y anexa su línea al registro. No devuelve nada: es un
/// efecto de telemetría; los fallos van al registro del demonio.
pub fn registrar_turno<B: Base>(e: &EntornoEvento<'_, B>, prompt: &str) {
    let Some(ruta) = e.hooks.registro_canary() else {
        return;
    };
    if let Err(m) = intentar(e, prompt, &ruta) {
        e.avisar(format!("[engram hook] log fallo: {m}"));
    }
}

fn intentar<B: Base>(
    e: &EntornoEvento<'_, B>,
    prompt: &str,
    ruta: &std::path::Path,
) -> Result<(), String> {
    let base = opciones_base(e, prompt)?;
    // Fuera del cerrojo: embeber tarda y el almacén es de todos.
    let vector = e
        .consultas
        .vector_de_consulta(prompt)
        .map_err(|x| x.to_string())?;
    let motor = &e.herramientas.recall.motor;
    let uno = |o: &Objeto| -> Result<_, String> {
        recuperar_con_vector(
            e.base,
            &vector,
            prompt,
            &OpcionesRecall::desde_js(o),
            motor,
            e.ahora,
        )
    };
    let activo = e
        .base
        .con(|a| a.leer(experimentos::activo))
        .map_err(|x| x.mensaje_cliente())?;
    let (filas, exp, profundidad) = match activo {
        Some(exp) => {
            let a = recuperar_con_vector(
                e.base,
                &vector,
                prompt,
                &brazo(&base, &exp, "armA"),
                motor,
                e.ahora,
            )?;
            let b = recuperar_con_vector(
                e.base,
                &vector,
                prompt,
                &brazo(&base, &exp, "armB"),
                motor,
                e.ahora,
            )?;
            let profundidad = a.profundidad;
            let entrelazado = entrelazar_brazos(a.filas, b.filas, prompt, &exp);
            (entrelazado.filas, Some(entrelazado.meta), profundidad)
        }
        None => {
            let r = uno(&base)?;
            (r.filas, None, r.profundidad)
        }
    };
    let (huella, longitud) = huella_de_consulta(prompt);
    let mut linea = Objeto::new();
    linea.insertar("ts", Valor::Texto(iso_desde_ms(e.ahora)));
    linea.insertar("backend", Valor::Texto(backend_activo(e.config)));
    linea.insertar("query_hash", Valor::Texto(huella));
    linea.insertar("query_len", Valor::Numero(longitud as f64));
    linea.insertar("n_candidates", Valor::Numero(filas.len() as f64));
    linea.insertar("n_injected", Valor::Numero(filas.len() as f64));
    linea.insertar("filter_active", Valor::Booleano(false));
    // El canario no inyecta nada (bloque vacío): todos los candidatos son «inyectados» y ninguno
    // descartado, como en Node.
    linea.insertar("discarded_ids", Valor::Lista(Vec::new()));
    linea.insertar(
        "injected",
        Valor::Lista(filas.iter().map(candidato).collect()),
    );
    linea.insertar("mode", Valor::Texto("NONE".to_string()));
    linea.insertar("bytes", Valor::Numero(0.0));
    linea.insertar("tokens_est", Valor::Numero(0.0));
    if let Some(p) = profundidad {
        linea.insertar("auto_depth", p.a_json());
    }
    if let Some(x) = exp {
        linea.insertar("exp", Valor::Objeto(x));
    }
    anexar(ruta, linea);
    afinar_si_toca(e);
    Ok(())
}

/// Lazo de autorregulación de la profundidad automática: si pasaron 24 h desde el último disparo,
/// MARCA el instante (antes de lanzar, para que dos turnos seguidos no lo lancen dos veces) y
/// lanza el afinador como proceso independiente que no bloquea el turno. Mejor esfuerzo.
fn afinar_si_toca<B: Base>(e: &EntornoEvento<'_, B>) {
    let resultado = e.base.con(|a| {
        let ultimo = a
            .leer(|l| meta::leer(l, CLAVE_AFINADO))?
            .map_or(0.0, |v| analizar_entero_js(&v));
        let ultimo = if ultimo.is_nan() { 0.0 } else { ultimo };
        if (e.ahora as f64) - ultimo < TTL_AFINADO_MS as f64 {
            return Ok(false);
        }
        a.escribir(|t| meta::fijar(t, CLAVE_AFINADO, &e.ahora.to_string()))?;
        Ok(true)
    });
    match resultado {
        Ok(true) => {
            if let Some(lanzar) = e.afinador {
                lanzar();
            }
        }
        Ok(false) => {}
        Err(x) => e.avisar(format!(
            "[engram hook] autodepth-tune omitido: {}",
            x.mensaje_cliente()
        )),
    }
}
