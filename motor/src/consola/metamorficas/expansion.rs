//! Propiedad 5, EXPANSIÓN SEMÁNTICA: gated, con sonda de serendipia (sin oráculo).
//!
//! Invariante FALSABLE: activar `expand_semantic` JAMÁS cambia el ranking PRIMARIO (mismos ids,
//! mismo orden); solo ANEXA vecinos entre dominios. Es la guardia de que la expansión no se cuela
//! en el ranking. El VALOR del vecino (¿sirve?) no es invariante —es comportamental— y lo mide la
//! sonda `in_primary_topk` del canario, no este test: inventar un test de invariante para el valor
//! sería el antipatrón evidencia-contra-profilaxis. Aquí solo se informa de cuántos vecinos son
//! señal nueva. Se corre ANTES de ruido y duplicados para no medir sobre distractores insertados.
//!
//! Puerta pública: [`comprobar`].

use super::informe::Veredicto;
use super::sesion::{ids, Sesion};
use crate::almacen::grafo::reconstruir_aristas_semanticas;
use crate::compat_js::cortar_utf16;
use crate::json::{Objeto, Valor};

/// Corte del grafo semántico para esta prueba.
const UMBRAL_ARISTAS: f64 = 0.82;
/// Vecinos por nodo del grafo (el valor por defecto de la orden de tejido).
const VECINOS_POR_NODO: usize = 10;
/// Canal que marca un anexo de la expansión semántica.
const CANAL: &str = "semantic_expansion";

const CONSULTAS: [&str; 4] = [
    "cómo se construye el grafo de co-ocurrencia entre memorias",
    "qué es el RRF y la fusión con BM25",
    "cómo se calcula la recencia con power law",
    "cómo comparten memoria agentes distintos como Claude y Gemini",
];

fn unir(ids: &[i64]) -> String {
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

/// Comprueba la propiedad sobre las consultas fijas.
///
/// # Errors
/// El mensaje del fallo del almacén, del embebedor o del recall.
pub fn comprobar(s: &mut Sesion<'_>) -> Result<Veredicto, String> {
    let ahora = s.ahora;
    s.almacen
        .escribir(|t| reconstruir_aristas_semanticas(t, UMBRAL_ARISTAS, VECINOS_POR_NODO, ahora))
        .map_err(|e| e.mensaje_cliente())?;
    let (mut cumplen, mut total, mut anexados, mut nuevos) = (0, 0, 0, 0);
    let mut notas = Vec::new();
    for q in CONSULTAS {
        let base = s.recuperar_top(q, 5)?;
        let mut con = Objeto::new();
        con.insertar("top_k", Valor::Numero(5.0));
        con.insertar("expand_semantic", Valor::Booleano(true));
        let expandida = s.recuperar(q, &con)?;
        let primarias: Vec<_> = expandida
            .iter()
            .filter(|f| f.alcance != Some(CANAL))
            .cloned()
            .collect();
        let vecinos: Vec<_> = expandida
            .iter()
            .filter(|f| f.alcance == Some(CANAL))
            .collect();
        anexados += vecinos.len();
        nuevos += vecinos
            .iter()
            .filter(|f| f.en_top_k_primario == Some(false))
            .count();
        total += 1;
        let (antes, despues) = (unir(&ids(&base)), unir(&ids(&primarias)));
        if antes == despues {
            cumplen += 1;
        } else {
            notas.push(format!(
                "\"{}…\": el flag ALTERÓ el primario [{antes}] → [{despues}]",
                cortar_utf16(q, 0, 34)
            ));
        }
    }
    notas.push(format!(
        "sonda: {anexados} vecinos anexados · {nuevos} con in_primary_topk=false (señal nueva; su utilidad la juzga el canary, no este test)"
    ));
    Ok(Veredicto {
        nombre: "5. EXPANSIÓN SEMÁNTICA · gated (no altera el primario) + sonda de serendipia",
        cumplen,
        total,
        notas,
    })
}
