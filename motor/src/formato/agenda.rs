//! Render de la agenda: acciones pendientes y handoff (las partes de texto de `src/pending.js` y
//! `src/handoff.js`).
//!
//! Lo comparten la herramienta MCP (`pending list`, `handoff get`), el reloj de toques del demonio
//! (el aviso de una pendiente vencida) y, cuando se porten, los hooks de arranque: un render por
//! salida, no uno por consumidor.
//!
//! Sin reloj ni zona ocultos: el instante y la zona horaria llegan como argumentos. Las horas que
//! el usuario compara con su reloj van en hora LOCAL ([`fecha_corta_local`]); el índice de handoffs
//! va en UTC ([`fecha_corta`]), como en Node.
//!
//! Fallo de fecha: donde Node lanzaría `RangeError: Invalid time value` (un instante fuera del rango
//! de fechas de JS) estas funciones devuelven `None` y el llamador pone el error.
//!
//! Puerta pública: [`MARGEN_REPOSICION_MS`], [`render_pendientes`], [`GrupoDeAmbito`],
//! [`otros_ambitos`], [`indice_de_ambitos`], [`render_vencida`], [`render_handoff`],
//! [`indice_de_handoffs`], [`LINEA_DE_TRASPASO_QUE_NO_CABE`], [`linea_de_otros_traspasos`].

use super::spark::fecha_corta;
use crate::almacen::modelo::{Memoria, Pendiente, PendienteVencida};
use crate::compat_js::{
    comparar_locale, cortar_utf16, es_espacio_js, fecha_corta_local, hora_local, longitud_utf16,
    redondear_js, ZonaHoraria,
};
use crate::vocabulario::clave_de_ambito;

/// Margen tras la reposición del límite de uso antes de despertar (`MARGEN_REPOSICION_MS`): el
/// aviso resta este margen para pintar la hora real de la reposición.
pub const MARGEN_REPOSICION_MS: i64 = 90_000;
/// Longitud máxima del trigger en el índice de otros proyectos (`INDEX_TRIGGER_MAX`).
const INDICE_TRIGGER_MAX: usize = 80;

/// `#humanDelta`: minutos hasta 59, horas hasta 47 y días después, redondeando como `Math.round`.
fn delta_humano(ms: i64) -> String {
    let minutos = redondear_js(ms as f64 / 60_000.0);
    if minutos < 60.0 {
        return format!("{minutos}min");
    }
    let horas = redondear_js(minutos / 60.0);
    if horas < 48.0 {
        return format!("{horas}h");
    }
    format!("{}d", redondear_js(horas / 24.0))
}

/// `#temporalTag`: `(event)` sin plazo; si no, cuánto falta o cuánto hace que venció.
fn etiqueta_temporal(due_at: Option<i64>, ahora: i64) -> String {
    let Some(due) = due_at else {
        return "(event)".to_string();
    };
    // `due_at` viene del disco: un valor corrupto cercano al límite de i64 daría la vuelta en
    // release (sin `overflow-checks`) y pintaría un plazo absurdo.
    let delta = due.saturating_sub(ahora);
    if delta <= 0 {
        format!("⏰ vencida hace {}", delta_humano(delta.saturating_neg()))
    } else {
        format!("⏰ vence en {}", delta_humano(delta))
    }
}

/// `render(rows, {now})`: una línea por pendiente y, si el detalle difiere del trigger, su `↳`.
pub fn render_pendientes(filas: &[Pendiente], ahora: i64) -> String {
    let mut lineas = Vec::new();
    for r in filas {
        let despierta = if r.wake_origin.is_some() {
            " · 🔔 despierta la sesión"
        } else {
            ""
        };
        lineas.push(format!(
            "📋 #{} · {}{despierta} · {}",
            r.id,
            etiqueta_temporal(r.due_at, ahora),
            r.trigger
        ));
        if !r.lesson.is_empty() && r.lesson != r.trigger {
            lineas.push(format!("↳ {}", r.lesson));
        }
    }
    lineas.join("\n")
}

/// Pendientes vivas de un proyecto ajeno, agrupadas (`listOtherScopes`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrupoDeAmbito {
    /// El `project_scope` tal cual lo guardó la fila más reciente del grupo.
    pub ambito: String,
    /// Cuántas pendientes vivas tiene.
    pub cuenta: usize,
    /// `updated_at` de la más reciente.
    pub ultima: i64,
    /// Trigger de la más reciente.
    pub trigger: String,
}

/// `listOtherScopes`: agrupa por clave de casado las pendientes de OTROS proyectos (ni globales ni
/// del ámbito pedido), más pendientes primero y, en empate, por nombre. Recibe TODAS las vivas.
pub fn otros_ambitos(todas: &[Pendiente], ambito: Option<&str>) -> Vec<GrupoDeAmbito> {
    let clave = clave_de_ambito(ambito);
    let mut grupos: Vec<(String, GrupoDeAmbito)> = Vec::new();
    for fila in todas {
        let Some(k) = clave_de_ambito(fila.project_scope.as_deref()) else {
            continue;
        };
        if Some(&k) == clave.as_ref() {
            continue;
        }
        let ambito_fila = fila.project_scope.clone().unwrap_or_default();
        match grupos.iter_mut().find(|(g, _)| *g == k) {
            None => grupos.push((
                k,
                GrupoDeAmbito {
                    ambito: ambito_fila,
                    cuenta: 1,
                    ultima: fila.updated_at,
                    trigger: fila.trigger.clone(),
                },
            )),
            Some((_, g)) => {
                g.cuenta += 1;
                if fila.updated_at > g.ultima {
                    g.ultima = fila.updated_at;
                    g.trigger = fila.trigger.clone();
                    g.ambito = ambito_fila;
                }
            }
        }
    }
    let mut lista: Vec<GrupoDeAmbito> = grupos.into_iter().map(|(_, g)| g).collect();
    // `sort` de JS es estable, como `sort_by`.
    lista.sort_by(|a, b| {
        b.cuenta
            .cmp(&a.cuenta)
            .then_with(|| comparar_locale(&a.ambito, &b.ambito))
    });
    lista
}

/// `#recorta`: corta en `max` unidades UTF-16, por el último espacio si queda más allá del 60 %,
/// y añade `…`.
fn recorta(texto: &str, max: usize) -> String {
    if longitud_utf16(texto) <= max {
        return texto.to_string();
    }
    let corte = cortar_utf16(texto, 0, max);
    let base = match corte.rfind(' ') {
        Some(i) if longitud_utf16(&corte[..i]) as f64 > max as f64 * 0.6 => &corte[..i],
        _ => corte,
    };
    format!("{}…", base.trim_end_matches(es_espacio_js))
}

/// `renderScopeIndex`: una línea por proyecto ajeno. `None` si una fecha no se puede pintar.
pub fn indice_de_ambitos(grupos: &[GrupoDeAmbito], zona: ZonaHoraria) -> Option<String> {
    let mut lineas = Vec::with_capacity(grupos.len());
    for g in grupos {
        lineas.push(format!(
            "- «{}» · {} pendiente{} · {} · {}",
            g.ambito,
            g.cuenta,
            if g.cuenta == 1 { "" } else { "s" },
            fecha_corta_local(g.ultima, zona)?,
            recorta(&g.trigger, INDICE_TRIGGER_MAX)
        ));
    }
    Some(lineas.join("\n"))
}

/// `renderVencida`: el aviso de una pendiente vencida (o de la reposición del límite de uso).
pub fn render_vencida(fila: &PendienteVencida, zona: ZonaHoraria) -> Option<String> {
    if fila.wake_origin.as_deref() == Some("limite") {
        let hora = hora_local(fila.due_at.saturating_sub(MARGEN_REPOSICION_MS), zona)?;
        return Some(format!(
            "⏰ Engram: el límite de uso se repuso a las {hora}. Revisa el trabajo que quedó cortado (subagentes incluidos) y reanúdalo."
        ));
    }
    Some(format!(
        "⏰ PENDIENTE VENCIDA: {} (venció {}) — al cumplirla: `pending done {}`",
        fila.trigger,
        fecha_corta_local(fila.due_at, zona)?,
        fila.id
    ))
}

/// `Handoff.render`: el resumen, el detalle si difiere y el recordatorio de cerrarlo.
pub fn render_handoff(h: &Memoria) -> String {
    let mut lineas = vec![format!("🎯 {}", h.trigger)];
    if !h.lesson.is_empty() && h.lesson != h.trigger {
        lineas.push(String::new());
        lineas.push(h.lesson.clone());
    }
    lineas.push(String::new());
    lineas.push(
        "*al retomar el trabajo: `handoff clear` (o písalo con el siguiente `handoff set`)*"
            .to_string(),
    );
    lineas.join("\n")
}

/// `Handoff.renderIndex`: una línea por slot vivo (fecha en UTC, como en Node).
pub fn indice_de_handoffs(filas: &[Memoria]) -> String {
    filas
        .iter()
        .map(|r| {
            format!(
                "- «{}» · {} · {}",
                r.project_scope.as_deref().unwrap_or("(sin proyecto)"),
                fecha_corta(r.updated_at),
                r.trigger
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Línea de arranque cuando el handoff del proyecto existe pero no cabe entero bajo el tope: avisa
/// de que está y de cómo leerlo, para que el agente no concluya que no hay traspaso.
pub const LINEA_DE_TRASPASO_QUE_NO_CABE: &str =
    "🔄 Hay un traspaso de este proyecto que no cabe aquí → `handoff get`";

/// Línea de arranque cuando el proyecto no tiene handoff pero otros ámbitos sí: cuántos hay vivos
/// y los `nombrados` primeros (la lista llega con el más reciente primero). `None` si no hay
/// ninguno. Gemela de la línea de pendientes de otros proyectos.
pub fn linea_de_otros_traspasos(vivos: &[Memoria], nombrados: usize) -> Option<String> {
    if vivos.is_empty() {
        return None;
    }
    let cabeza = vivos
        .iter()
        .take(nombrados)
        .map(|h| h.project_scope.as_deref().unwrap_or("(sin proyecto)"))
        .collect::<Vec<_>>()
        .join(", ");
    let resto = if vivos.len() > nombrados {
        format!(" y {} más", vivos.len() - nombrados)
    } else {
        String::new()
    };
    Some(format!(
        "🔄 Sin traspaso en este proyecto · {} vivo{} en otros: {cabeza}{resto} → `handoff get` con `project_scope`",
        vivos.len(),
        if vivos.len() == 1 { "" } else { "s" }
    ))
}

#[cfg(test)]
mod pruebas {
    use super::*;
    use crate::almacen::id::idm;

    fn pendiente(id: i64, ambito: Option<&str>, actualizada: i64, trigger: &str) -> Pendiente {
        Pendiente {
            id: idm(id),
            trigger: trigger.to_string(),
            lesson: trigger.to_string(),
            cue_kind: Some("event".into()),
            due_at: None,
            project_scope: ambito.map(str::to_string),
            created_at: actualizada,
            updated_at: actualizada,
            wake_origin: None,
            wake_session: None,
        }
    }

    #[test]
    fn deltas_como_math_round() {
        assert_eq!(delta_humano(29_999), "0min");
        assert_eq!(delta_humano(30_000), "1min");
        assert_eq!(delta_humano(59 * 60_000 + 29_999), "59min");
        assert_eq!(delta_humano(59 * 60_000 + 30_000), "1h");
        assert_eq!(delta_humano(47 * 3_600_000 + 29 * 60_000), "47h");
        assert_eq!(delta_humano(47 * 3_600_000 + 30 * 60_000), "2d");
        assert_eq!(etiqueta_temporal(Some(10), 10), "⏰ vencida hace 0min");
        assert_eq!(etiqueta_temporal(Some(11), 10), "⏰ vence en 0min");
    }

    #[test]
    fn otros_ambitos_agrupa_por_clave_y_ordena() {
        let filas = [
            pendiente(1, Some("Beta"), 5, "b1"),
            pendiente(2, Some("beta"), 9, "b2"),
            pendiente(3, None, 9, "global"),
            pendiente(4, Some("Alfa"), 1, "a1"),
            pendiente(5, Some("Gamma"), 1, "g1"),
            pendiente(6, Some("Mío"), 1, "m1"),
        ];
        let g = otros_ambitos(&filas, Some("mio"));
        let nombres: Vec<(&str, usize, &str)> = g
            .iter()
            .map(|x| (x.ambito.as_str(), x.cuenta, x.trigger.as_str()))
            .collect();
        assert_eq!(
            nombres,
            [("beta", 2, "b2"), ("Alfa", 1, "a1"), ("Gamma", 1, "g1")]
        );
    }

    #[test]
    fn recorta_por_espacio_o_en_seco() {
        assert_eq!(recorta("corto", 80), "corto");
        let largo = format!("{} final", "palabra ".repeat(12));
        assert_eq!(recorta(&largo, 80).chars().count(), 80);
        assert!(recorta(&largo, 80).ends_with("palabra…"));
        assert_eq!(recorta(&"x".repeat(90), 80), format!("{}…", "x".repeat(80)));
    }
}
