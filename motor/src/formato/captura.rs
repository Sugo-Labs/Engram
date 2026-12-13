//! Textos de respuesta de las herramientas de captura (`remember` y `correct`), byte a byte los de
//! `handleRemember`, `indexMemory` y `handleCorrect` de Node.
//!
//! Por qué aquí: la herramienta decide QUÉ pasó y este módulo es el único dueño de CÓMO se cuenta.
//! Los números van con el `toFixed(2)` de JavaScript y el trigger se recorta a 57 unidades UTF-16
//! más `…` cuando pasa de 60 (sin partir parejas de sustitutos, D-6).
//!
//! Puerta pública: [`lint_rechazado`], [`casi_duplicadas`], [`ya_existia`], [`guardada`],
//! [`Guardada`], [`Destino`], [`olfato`], [`linea_fuga_saneada`], [`corregida`], [`sin_cambios`],
//! [`supersedida_sin_force`].

use crate::almacen::recuperacion::CandidatoSimilar;
use crate::almacen::IdMemoria;
use crate::compat_js::{a_fijo_js, cortar_utf16, longitud_utf16};

/// `❌ No guardada — lint de calidad: …`.
pub fn lint_rechazado(errores: &[String]) -> String {
    format!(
        "❌ No guardada — lint de calidad: {}\nCorrige los puntos, o reintenta con force:true si es deliberado.",
        errores.join(" ")
    )
}

/// `⚠️ No guardada — hay N memoria(s) casi-duplicada(s) …` con la lista y las opciones.
pub fn casi_duplicadas(lista: &[CandidatoSimilar], umbral: f64) -> String {
    let filas: Vec<String> = lista
        .iter()
        .map(|s| {
            format!(
                "  • #{} (sim {}) «{}»",
                s.id,
                a_fijo_js(s.similitud, 2),
                s.trigger
            )
        })
        .collect();
    format!(
        "⚠️ No guardada — hay {} memoria(s) casi-duplicada(s) (≥{}, o por encima del umbral del mismo topic):\n{}\nOpciones: related_to:<id> (átomo DISTINTO pero emparentado: insertar y enlazar como hermanas) · supersedes:<id> (si refina una existente) · force:true (insertar igual, sin vínculo) · abortar.",
        lista.len(),
        a_fijo_js(umbral, 2),
        filas.join("\n")
    )
}

/// `↩️ Ya existía (#id, mismo contenido) — no se duplica.`
pub fn ya_existia(id: IdMemoria) -> String {
    format!("↩️ Ya existía (#{id}, mismo contenido) — no se duplica.")
}

/// Aviso del olfato de obsolescencia (🦨).
pub fn olfato(topic: &str, ids: &[IdMemoria]) -> String {
    let lista: Vec<String> = ids.iter().map(|i| format!("#{i}")).collect();
    format!(
        "🦨 {} hermano(s) del topic «{topic}» huelen a desfasados (mismo topic, alta similitud, más viejos y de estado). ¿Los supersede esta nueva ({})? El supersede lo firmas tú (adn-011).",
        ids.len(),
        lista.join(", ")
    )
}

/// Línea de registro cuando el saneado reparó una fuga de serialización.
pub fn linea_fuga_saneada(recuperados: &[String]) -> String {
    let campos = if recuperados.is_empty() {
        "(solo limpieza de lesson)".to_string()
    } else {
        recuperados.join(", ")
    };
    format!("[remember] fuga de serialización del tool-call saneada; campos recuperados: {campos}")
}

/// Qué se hizo además de insertar.
#[derive(Debug, Clone, PartialEq)]
pub enum Destino {
    /// Inserción simple: lleva el `⚓` si hubo ancla y la nota de la fuga si se saneó.
    Simple {
        /// Hubo ancla.
        ancla: bool,
        /// Se saneó una fuga de serialización.
        reparada: bool,
    },
    /// Inserción que sustituye a otra.
    Sustituye(IdMemoria),
    /// Inserción enlazada como hermana de otra, con la similitud si se pudo calcular.
    Hermana(IdMemoria, Option<f64>),
}

/// Una captura que entró.
#[derive(Debug, Clone, PartialEq)]
pub struct Guardada<'a> {
    /// Memoria creada.
    pub id: IdMemoria,
    /// Trigger tal como se guardó.
    pub trigger: &'a str,
    /// Topic realmente guardado (normalizado y quizá reusado).
    pub topic: Option<&'a str>,
    /// Qué más se hizo además de insertar.
    pub destino: Destino,
    /// Reuso de topic: `(propuesto, adoptado)`.
    pub ajuste: Option<(Option<&'a str>, &'a str)>,
    /// Avisos del lint de calidad de la captura.
    pub avisos_lint: &'a [String],
    /// Texto del olfato, si hubo hermanos desfasados.
    pub olfato: Option<&'a str>,
}

/// `trigger.length > 60 ? trigger.slice(0, 57) + '…' : trigger`.
fn trigger_corto(trigger: &str) -> String {
    if longitud_utf16(trigger) > 60 {
        format!("{}…", cortar_utf16(trigger, 0, 57))
    } else {
        trigger.to_string()
    }
}

/// `✅ Guardada #id …` con los avisos de reuso, lint y olfato.
pub fn guardada(g: &Guardada<'_>) -> String {
    let corto = trigger_corto(g.trigger);
    let topic = g.topic.filter(|t| !t.is_empty()).unwrap_or("sin topic");
    let mut texto = match &g.destino {
        Destino::Sustituye(vieja) => {
            format!(
                "✅ Guardada #{} «{corto}» · marcada como sustituta de #{vieja}.",
                g.id
            )
        }
        Destino::Hermana(otra, similitud) => {
            let sim = similitud.map_or(String::new(), |s| format!(" (sim {})", a_fijo_js(s, 2)));
            format!(
                "✅ Guardada #{} · {topic} «{corto}» · enlazada como hermana de #{otra}{sim}",
                g.id
            )
        }
        Destino::Simple { ancla, reparada } => format!(
            "✅ Guardada #{} · {topic} «{corto}»{}{}",
            g.id,
            if *ancla { " · ⚓" } else { "" },
            if *reparada {
                " · se saneó una fuga de serialización del tool-call"
            } else {
                ""
            }
        ),
    };
    if let Some((de, a)) = g.ajuste {
        texto.push_str(&format!(
            "\n🏷️ topic reusado por consenso de vecinos: «{}» → «{a}».",
            de.unwrap_or("(ninguno)")
        ));
    }
    if !g.avisos_lint.is_empty() {
        texto.push_str(&format!("\n⚠️ {}", g.avisos_lint.join("\n⚠️ ")));
    }
    if let Some(o) = g.olfato {
        texto.push('\n');
        texto.push_str(o);
    }
    texto
}

/// Mensaje de `correct` cuando se corrigió.
pub fn corregida(id: IdMemoria, campos: &[&str], forzada: bool) -> String {
    let lista = if campos.is_empty() {
        "entidades".to_string()
    } else {
        campos.join(", ")
    };
    format!(
        "Memoria id={id} corregida in-place (campos: {lista}). Sin fila nueva.{}",
        if forzada {
            " ⚠ force: se editó una versión HISTÓRICA supersedida a propósito."
        } else {
            ""
        }
    )
}

/// Mensaje de `correct` sin cambios efectivos.
pub fn sin_cambios(id: IdMemoria) -> String {
    format!(
        "Memoria id={id} sin cambios efectivos (los valores propuestos coinciden con los actuales)."
    )
}

/// Motivo de `correct` sobre una supersedida sin `force` (también es el mensaje).
pub fn supersedida_sin_force(id: IdMemoria, cabeza: IdMemoria) -> String {
    format!(
        "#{id} está SUPERSEDIDA → versión viva #{cabeza}. Corrige #{cabeza} (la viva), o pasa force:true para editar esta versión histórica a propósito."
    )
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn id(n: i64) -> IdMemoria {
        IdMemoria::nuevo(n).unwrap()
    }

    #[test]
    fn guardada_en_sus_tres_formas() {
        let largo = "a".repeat(61);
        let g = Guardada {
            id: id(7),
            trigger: &largo,
            topic: None,
            destino: Destino::Simple {
                ancla: true,
                reparada: false,
            },
            ajuste: Some((None, "riego")),
            avisos_lint: &["x".to_string()],
            olfato: Some("🦨 y"),
        };
        assert_eq!(
            guardada(&g),
            format!(
                "✅ Guardada #7 · sin topic «{}…» · ⚓\n🏷️ topic reusado por consenso de vecinos: «(ninguno)» → «riego».\n⚠️ x\n🦨 y",
                "a".repeat(57)
            )
        );
        let h = Guardada {
            destino: Destino::Hermana(id(3), Some(0.875)),
            trigger: "t",
            topic: Some("riego"),
            ajuste: None,
            avisos_lint: &[],
            olfato: None,
            ..g
        };
        assert_eq!(
            guardada(&h),
            "✅ Guardada #7 · riego «t» · enlazada como hermana de #3 (sim 0.88)"
        );
    }
}
