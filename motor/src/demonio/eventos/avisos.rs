//! Avisos de arranque (`buildStartupNotices` y el registro `NOTICES` de `src/notices.js`).
//!
//! Se piden SOLO en el BOOT de una sesión, cada uno con su interruptor y aislado: uno que falle no
//! tumba a los demás (se anota y se sigue). El orden es el del registro de Node. Los interruptores
//! `ENGRAM_DISABLE_UPDATE_CHECK` y `ENGRAM_DISABLE_STARTUP_NOTICES` silencian TODO el arranque (el
//! primero es el nombre histórico del que dependen tests y CI).
//!
//! Qué se porta: el traspaso de marca, los veredictos del juez continuo, los clústeres de topics
//! casi duplicados, la cosecha de pendientes disfrazadas y el aviso de versión nueva (que SOLO lee la
//! caché local de [`crate::actualizador::cache`]: el hook jamás toca la red; si está rancia pide el
//! refresco al demonio, que lo hace en un hilo; D-450 a D-452 y D-520 a D-529). Qué no
//! (divergencia D-115): el aviso de telemetría federada (su estado vive en el buzón de Node); en Rust
//! no existe, así que no hay nada que avisar.
//!
//! Puerta pública: [`avisos_de_arranque`].

use super::EntornoEvento;
use crate::actualizador::{aviso_de_version, cache, comprobar, Version};
use crate::almacen::cosecha::resumir;
use crate::almacen::estadisticas::conteos_de_topics;
use crate::almacen::experimentos::veredictos_recientes;
use crate::avisos::aviso_de_traspaso;
use crate::herramientas::contexto::Base;
use crate::json::{leer, numero_a_texto, Valor};
use crate::lectura_acotada::{leer_texto_estricto, TOPE_FICHERO_DE_USUARIO};
use crate::rutas::{directorio_personal, Rutas};
use crate::vocabulario::topics::detectar_clusters_de_topics;

/// Ventana de los veredictos que se anuncian (24 h).
const VENTANA_VEREDICTOS_MS: i64 = 86_400_000;
/// Clústeres de topics que se citan como ejemplo.
const EJEMPLOS_DE_CLUSTERS: usize = 3;

/// ¿Está apagado un aviso? `1` o `true` lo apagan, con la semántica común de [`Config::booleano`]
/// (auditoría 09/12, M1-16). El interruptor de la comprobación de versión conserva su dueño
/// ([`comprobar::desactivada`]) para que el aviso y la comprobación no discrepen (M3-09).
fn apagado(e: &EntornoEvento<'_, impl Base>, variable: &str) -> bool {
    if variable == comprobar::INTERRUPTOR {
        return comprobar::desactivada(e.config);
    }
    e.config.booleano(variable, false)
}

/// Un JSON del disco o `None` si falta, no se puede leer o supera el tope (`readSafe`). Tope de
/// fichero de usuario: `~/.claude.json` lo escribe el cliente y crece con el uso.
fn json_seguro(ruta: &std::path::Path) -> Option<Valor> {
    leer(&leer_texto_estricto(ruta, TOPE_FICHERO_DE_USUARIO).ok()?).ok()
}

/// El aviso del traspaso de marca: lee el `.mcp.json` del proyecto y el `~/.claude.json` del
/// usuario (la migración pudo registrar `engram` a nivel de usuario dejando un residuo en el
/// proyecto: hay que mirar los dos para no avisar en falso).
fn traspaso<B: Base>(e: &EntornoEvento<'_, B>) -> Option<String> {
    let proyecto = e.raiz.join(".mcp.json");
    if !proyecto.exists() {
        return None;
    }
    let usuario = directorio_personal(e.config)
        .and_then(|h| json_seguro(&std::path::Path::new(&h).join(".claude.json")));
    aviso_de_traspaso(json_seguro(&proyecto).as_ref(), usuario.as_ref())
}

/// Versión nueva disponible: lee SOLO la caché que refresca el demonio y decide con el aviso del
/// actualizador. La versión instalada es la del ejecutable en marcha, no la de un `package.json`.
fn version_nueva<B: Base>(e: &EntornoEvento<'_, B>) -> Result<Option<String>, String> {
    let Ok(actual) = Version::del_ejecutable() else {
        return Ok(None);
    };
    let ruta = Rutas::desde_raiz(e.raiz).cache_de_actualizacion();
    let guardada = cache::leer(&ruta);
    // Caché rancia: se pide el refresco a quien lo hace en su propio hilo. Este aviso NO espera ni
    // toca la red (el arranque no puede pagar una consulta); el resultado se verá en el aviso de
    // la sesión siguiente, como en Node. La decisión de «está rancia» es de `cache::esta_rancia`.
    if cache::esta_rancia(guardada.as_ref(), e.ahora) {
        if let Some(refrescar) = e.refrescador {
            refrescar();
        }
    }
    Ok(aviso_de_version(guardada.as_ref(), actual))
}

/// Veredictos del juez continuo de las últimas 24 h.
fn veredictos<B: Base>(e: &EntornoEvento<'_, B>) -> Result<Option<String>, String> {
    let filas = e
        .base
        .con(|a| a.leer(|l| veredictos_recientes(l, e.ahora - VENTANA_VEREDICTOS_MS)))
        .map_err(|x| x.mensaje_cliente())?;
    if filas.is_empty() {
        return Ok(None);
    }
    let mut lineas = vec![
        "## 🧠📈 SUGO Engram — veredictos del juez continuo".to_string(),
        String::new(),
    ];
    for r in &filas {
        let marca = if r.status == "judge_broken" {
            "🚨 EL JUEZ ESTÁ ROTO (A/A con ganador)"
        } else {
            r.status.as_str()
        };
        lineas.push(format!(
            "- [{}] «{}» → **{marca}** (A {} · B {}). AVISA al usuario.",
            r.kind,
            r.name,
            numero_a_texto(r.wins_a),
            numero_a_texto(r.wins_b)
        ));
    }
    Ok(Some(lineas.join("\n")))
}

/// Clústeres de topics casi duplicados: solo SEÑALA; la fusión la firma el dueño.
fn clusters_de_topics<B: Base>(e: &EntornoEvento<'_, B>) -> Result<Option<String>, String> {
    let conteos = e
        .base
        .con(|a| a.leer(conteos_de_topics))
        .map_err(|x| x.mensaje_cliente())?;
    let clusters = detectar_clusters_de_topics(&conteos);
    if clusters.is_empty() {
        return Ok(None);
    }
    let ejemplos = clusters
        .iter()
        .take(EJEMPLOS_DE_CLUSTERS)
        .map(|c| {
            let nombres: Vec<&str> = c.topics.iter().map(|t| t.topic.as_str()).collect();
            format!("«{}»", nombres.join("» / «"))
        })
        .collect::<Vec<_>>()
        .join("; ");
    Ok(Some(format!(
        "## 🏷️ SUGO Engram — topics candidatos a fusión\n\nHay {} cluster(s) de topics casi-duplicados ({ejemplos}). Revísalos con `engram almacen topics`: propone la fusión; la firmas tú con `engram almacen topics --fusionar <viejo> <nuevo>` (metadato, no toca embeddings).",
        clusters.len()
    )))
}

/// Sparks del corpus que parecen memoria mal guardada (pendientes o handoffs disfrazados).
fn cosecha<B: Base>(e: &EntornoEvento<'_, B>) -> Result<Option<String>, String> {
    let ttl = e.herramientas.ttl_handoff_ms;
    let r = e
        .base
        .con(|a| a.leer(|l| resumir(l, e.ahora, ttl)))
        .map_err(|x| x.mensaje_cliente())?;
    if r.total == 0 {
        return Ok(None);
    }
    // Desglose por destino omitiendo los ceros: el aviso reparte a dos carriles y la retirada.
    let mut trozos = Vec::new();
    if r.pendiente > 0 {
        trozos.push(format!("{} → pendiente", r.pendiente));
    }
    if r.handoff > 0 {
        trozos.push(format!("{} → handoff de sesión", r.handoff));
    }
    if r.retiro > 0 {
        trozos.push(format!("{} → retirar (rancios)", r.retiro));
    }
    Ok(Some(format!(
        "## 📋 SUGO Engram — Sparks que parecen memoria mal guardada\n\nHay {} Spark(s) del corpus que parecen memoria mal guardada ({}). Revísalos con `engram almacen cosecha`: propone reconvertirlos (a pendiente o a handoff) o retirar los rancios; lo firmas tú.",
        r.total,
        trozos.join(" · ")
    )))
}

/// Los avisos de arranque habilitados, en el orden del registro y cada uno aislado.
pub fn avisos_de_arranque<B: Base>(e: &EntornoEvento<'_, B>) -> Vec<String> {
    if apagado(e, comprobar::INTERRUPTOR) || apagado(e, "ENGRAM_DISABLE_STARTUP_NOTICES") {
        return Vec::new();
    }
    type Aviso<B> = fn(&EntornoEvento<'_, B>) -> Result<Option<String>, String>;
    let registro: [(&str, &str, Aviso<B>); 5] = [
        ("rebrand-sle", "ENGRAM_DISABLE_REBRAND_NOTICE", |e| {
            Ok(traspaso(e))
        }),
        ("update-check", comprobar::INTERRUPTOR, version_nueva),
        (
            "experiments",
            "ENGRAM_DISABLE_EXPERIMENT_NOTICE",
            veredictos,
        ),
        (
            "topic-clusters",
            "ENGRAM_DISABLE_TOPIC_NOTICE",
            clusters_de_topics,
        ),
        (
            "pending-harvest",
            "ENGRAM_DISABLE_PENDING_HARVEST_NOTICE",
            cosecha,
        ),
    ];
    let mut salida = Vec::new();
    for (id, interruptor, construir) in registro {
        if apagado(e, interruptor) {
            continue;
        }
        match construir(e) {
            Ok(Some(texto)) if !texto.is_empty() => salida.push(texto),
            Ok(_) => {}
            Err(m) => e.avisar(format!("[notices] warn: aviso «{id}» fallido: {m}")),
        }
    }
    salida
}
