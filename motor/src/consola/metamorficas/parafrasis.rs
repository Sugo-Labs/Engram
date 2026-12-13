//! Propiedad 3, PARÁFRASIS E IDIOMA: pares escritos a mano (no circulares).
//!
//! Reformular o traducir la MISMA pregunta no debe cambiar el top-1. No se nombra ningún
//! «relevante» (eso sería circular): solo se exige que el resultado sea ESTABLE bajo una
//! transformación de superficie. Tolera empates cercanos: vale si el top-1 de cada uno está en el
//! top-3 del otro. Un par que diverge es una señal real de sensibilidad a la forma.
//!
//! Puerta pública: [`comprobar`].

use super::informe::Veredicto;
use super::sesion::{ids, primero, Sesion};
use crate::compat_js::cortar_utf16;

/// Pares (consulta, variante) con la misma intención: ES↔EN, registro coloquial, sinónimos.
const PARES: [(&str, &str); 8] = [
    (
        "cómo se calcula la recencia con power law",
        "how is recency computed using a power-law decay",
    ),
    (
        "qué threshold de similitud usar para deduplicar memorias",
        "a partir de qué parecido considero que dos memorias están repetidas",
    ),
    (
        "el indexer embebe solo el trigger o también la lesson",
        "does the indexer embed only the trigger field or also the lesson",
    ),
    (
        "cómo se construye el grafo de co-ocurrencia entre memorias",
        "de qué forma se teje el grafo por co-ocurrencia de uso",
    ),
    (
        "qué es el RRF y la fusión con BM25",
        "eso de mezclar el ranking léxico con el vectorial, cómo era",
    ),
    (
        "diferencia entre forget y supersede al retirar una memoria",
        "difference between forget and supersede when removing a memory",
    ),
    (
        "por qué los embeddings corren en CPU y no en GPU",
        "por qué no tiramos de la tarjeta gráfica para los embeddings",
    ),
    (
        "cómo comparten memoria agentes distintos como Claude y Gemini",
        "qué es la mente colmena entre clientes MCP",
    ),
];

/// Comprueba la propiedad sobre los pares.
///
/// # Errors
/// El mensaje del fallo del embebedor o del recall.
pub fn comprobar(s: &mut Sesion<'_>) -> Result<Veredicto, String> {
    let (mut cumplen, mut total) = (0, 0);
    let mut notas = Vec::new();
    for (q, v) in PARES {
        let a = s.recuperar_top(q, 3)?;
        let b = s.recuperar_top(v, 3)?;
        total += 1;
        let (cima_a, cima_b) = (primero(&a), primero(&b));
        let estable = match (cima_a, cima_b) {
            (Some(x), Some(y)) => x == y || (ids(&b).contains(&x) && ids(&a).contains(&y)),
            _ => false,
        };
        if estable {
            cumplen += 1;
        } else {
            let txt = |c: Option<i64>| c.map_or_else(|| "—".to_owned(), |i| i.to_string());
            notas.push(format!(
                "\"{}…\": top-1 #{} vs variante #{} (diverge)",
                cortar_utf16(q, 0, 34),
                txt(cima_a),
                txt(cima_b)
            ));
        }
    }
    Ok(Veredicto {
        nombre: "3. PARÁFRASIS/IDIOMA · top-1 estable bajo reformulación/traducción",
        cumplen,
        total,
        notas,
    })
}
