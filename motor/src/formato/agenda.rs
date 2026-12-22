//! Render de la agenda: acciones pendientes y handoff (las partes de texto de `src/pending.js` y
//! `src/handoff.js`).
//!
//! Lo comparten la herramienta MCP (`pending list`, `handoff get`), el reloj de toques del demonio
//! (el aviso de una pendiente vencida) y los eventos de hook: un render por
//! salida, no uno por consumidor.
//!
//! Sin reloj ni zona ocultos: el instante y la zona horaria llegan como argumentos. Las horas que
//! el usuario compara con su reloj van en hora LOCAL ([`fecha_corta_local`]); el índice de handoffs
//! va en UTC ([`fecha_corta`]), como en Node.
//!
//! Fallo de fecha: donde Node lanzaría `RangeError: Invalid time value` (un instante fuera del rango
//! de fechas de JS) estas funciones devuelven `None` y el llamador pone el error.
//!
//! Las listas de pendientes (`list`, `review`, cerrados) viven en `agenda/lista.rs`; lo que el modelo
//! recibe con el primer mensaje, en `agenda/primer_mensaje.rs`, y lo que se le dice después para que
//! se digan y se cierren, en `agenda/seguimiento.rs`.
//!
//! Puerta pública: [`MARGEN_REPOSICION_MS`], [`render_pendientes`], [`GrupoDeAmbito`],
//! [`otros_ambitos`], [`indice_de_ambitos`], [`render_vencida`], [`render_handoff`],
//! [`bloque_de_traspaso`], [`linea_de_traspaso_anunciado`], [`indice_de_handoffs`], [`LINEA_DE_TRASPASO_QUE_NO_CABE`], [`linea_de_otros_traspasos`] y lo que se
//! reexporta de los tres ficheros de arriba.

mod lista;
mod primer_mensaje;
mod seguimiento;

pub use lista::{
    linea_de_condicion, linea_de_siguientes, orden_de_cierre, render_cercanas, render_cerradas,
    render_pendientes, render_repaso, render_todas,
};
pub use primer_mensaje::{
    render_parecidos, render_primer_mensaje, render_tras_compactar, TOPE_DEL_BLOQUE,
};
pub use seguimiento::{nota_tras_commit, orden_de_decirlos, pregunta_de_cierre, DE_PASO};

use super::spark::fecha_corta;
use crate::almacen::modelo::{Memoria, Pendiente, PendienteVencida};
use crate::compat_js::{
    colapsar_espacios_js, cortar_utf16, es_espacio_js, fecha_corta_local, hora_local,
    longitud_utf16, recortar_js, redondear_js, ZonaHoraria,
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
fn etiqueta_temporal(fila: &Pendiente, ahora: i64) -> String {
    let Some(due) = fila.due_at else {
        return "(event)".to_string();
    };
    // `due_at` viene del disco: un valor corrupto cercano al límite de i64 daría la vuelta en
    // release (sin `overflow-checks`) y pintaría un plazo absurdo.
    let delta = due.saturating_sub(ahora);
    if fila.vencido_en(ahora) {
        format!("⏰ vencida hace {}", delta_humano(delta.saturating_neg()))
    } else {
        format!("⏰ vence en {}", delta_humano(delta))
    }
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
    lista::por_proyecto(todas)
        .into_iter()
        .filter_map(|(nombre, grupo)| {
            let nombre = nombre.filter(|n| clave_de_ambito(Some(n)) != clave)?;
            let ultima = lista::mas_reciente(&grupo)?;
            Some(GrupoDeAmbito {
                ambito: nombre.to_string(),
                cuenta: grupo.len(),
                ultima: ultima.updated_at,
                trigger: ultima.trigger.clone(),
            })
        })
        .collect()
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
        "⏰ PENDIENTE VENCIDA: {} (venció {}) — {}",
        fila.trigger,
        fecha_corta_local(fila.due_at, zona)?,
        orden_de_cierre(fila.id)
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

/// El handoff de la sesión anterior con su encabezado, como lo recibe el modelo sin pedirlo.
pub fn bloque_de_traspaso(h: &Memoria) -> String {
    format!(
        "## 🔄 Handoff de la sesión anterior\n\n{}",
        render_handoff(h)
    )
}

/// Línea de arranque cuando el handoff no cabe entero: de qué va y cuándo llega.
pub fn linea_de_traspaso_anunciado(h: &Memoria) -> String {
    format!(
        "🔄 Traspaso de la sesión anterior: «{}» · entero con el próximo mensaje del usuario (o `handoff get`)",
        colapsar_espacios_js(recortar_js(&h.trigger))
    )
}

/// Línea de arranque cuando no cabe ni [`linea_de_traspaso_anunciado`], o no se puede prometer: avisa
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
    use super::lista::pruebas::pendiente;
    use super::*;

    #[test]
    fn deltas_como_math_round() {
        assert_eq!(delta_humano(29_999), "0min");
        assert_eq!(delta_humano(30_000), "1min");
        assert_eq!(delta_humano(59 * 60_000 + 29_999), "59min");
        assert_eq!(delta_humano(59 * 60_000 + 30_000), "1h");
        assert_eq!(delta_humano(47 * 3_600_000 + 29 * 60_000), "47h");
        assert_eq!(delta_humano(47 * 3_600_000 + 30 * 60_000), "2d");
        let etiqueta = |due_at| {
            let fila = Pendiente {
                due_at,
                ..pendiente(1, None, 1, "x")
            };
            etiqueta_temporal(&fila, 10)
        };
        assert_eq!(etiqueta(None), "(event)");
        assert_eq!(etiqueta(Some(10)), "⏰ vencida hace 0min");
        assert_eq!(etiqueta(Some(11)), "⏰ vence en 0min");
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
