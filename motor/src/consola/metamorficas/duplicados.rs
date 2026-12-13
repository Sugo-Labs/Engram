//! Propiedad 4, DUPLICADOS: reinsertar un casi-duplicado debe COLAPSAR, no entrar en silencio.
//!
//! Con diez memorias activas reales se intenta capturar una variante (la misma lesson con un
//! sufijo) con el mismo topic. Colapsa si la captura la rechaza el lint de calidad o si avisa de
//! casi-duplicado; si ninguna de las dos la frena, entra y se anota. Las reglas son las de la
//! captura: [`revisar`] para el lint y [`CandidatoSimilar::es_casi_duplicada`] para el aviso, con
//! los umbrales de [`crate::herramientas::EntornoHerramientas`]; el banco no tiene reglas propias.
//!
//! Divergencia: la captura real puede además ajustar el topic al de sus vecinos antes de guardar;
//! aquí la variante entra con su topic tal cual (el ajuste no cambia si colapsa).
//!
//! Puerta pública: [`comprobar`].

use super::informe::Veredicto;
use super::sesion::Sesion;
use crate::almacen::memorias::NuevaMemoria;
use crate::almacen::recuperacion::{candidatos_similares, muestra_para_duplicados};
use crate::captura::revisar;
use crate::compat_js::{cortar_utf16, minimo_js};
use crate::vocabulario::topics::normalizar_topic;

/// Memorias de la muestra.
const MUESTRA: usize = 10;
/// Sufijo que vuelve la lesson una variante sin ser idéntica (el mismo `content_hash` colapsaría
/// por otra vía y no probaría el aviso de similitud).
const SUFIJO: &str = " (variante de prueba)";
/// Vecinos que se miran, como en la captura.
const VECINOS: usize = 5;

/// Comprueba la propiedad.
///
/// # Errors
/// El mensaje del fallo del almacén o del embebedor.
pub fn comprobar(s: &mut Sesion<'_>) -> Result<Veredicto, String> {
    let muestra = s
        .almacen
        .leer(|l| muestra_para_duplicados(l, MUESTRA))
        .map_err(|e| e.mensaje_cliente())?;
    let umbral = s.captura.umbral_duplicado;
    let mismo_topic = s.captura.umbral_mismo_topic;
    let (mut cumplen, mut total) = (0, 0);
    let mut notas = Vec::new();
    for m in muestra {
        // `m.lesson || 'x'`: una lesson vacía no llega (el SQL exige texto), pero se conserva.
        let lesson = format!(
            "{}{SUFIJO}",
            if m.lesson.is_empty() { "x" } else { &m.lesson }
        );
        let topic = normalizar_topic(Some(&m.topic));
        total += 1;
        let lint = revisar(
            &m.trigger,
            &lesson,
            Some("dedup metamórfico"),
            topic.as_deref(),
        );
        if !lint.errores.is_empty() {
            cumplen += 1;
            continue;
        }
        let vector = s
            .documentos
            .vector_de_documento(&m.trigger)
            .map_err(|e| e.to_string())?;
        let vecinos = s
            .almacen
            .leer(|l| {
                candidatos_similares(l, &vector, VECINOS, None, minimo_js(umbral, mismo_topic))
            })
            .map_err(|e| e.mensaje_cliente())?;
        if vecinos
            .iter()
            .any(|c| c.es_casi_duplicada(umbral, mismo_topic, topic.as_deref()))
        {
            cumplen += 1;
            continue;
        }
        let id = s.insertar(NuevaMemoria {
            trigger: m.trigger.clone(),
            lesson,
            evidence: Some("dedup metamórfico".to_owned()),
            topic,
            ..NuevaMemoria::default()
        })?;
        notas.push(format!(
            "\"{}…\": NO colapsó (inserted id={id})",
            cortar_utf16(&m.trigger, 0, 40)
        ));
    }
    Ok(Veredicto {
        nombre: "4. DEDUP · un casi-duplicado colapsa, no entra en silencio",
        cumplen,
        total,
        notas,
    })
}
