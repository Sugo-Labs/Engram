//! Reordenación PURA del recall con las puntuaciones del reranker (porte de `applyRerank`
//! y `docText` de `src/reranker.js`).
//!
//! No carga ningún modelo: recibe las puntuaciones ya calculadas, de modo que la paridad
//! con Node se prueba con puntuaciones sintéticas. Jurisdicción PARCIAL: solo se reordena
//! el tramo de precisión (los primeros `pool` candidatos); la cola serendípica queda tal
//! cual, porque el reranker lee la lesson y castiga justo las asociaciones remotas que el
//! recall quiere conservar.
//!
//! Separado en dos pasos a propósito: [`orden_rerank`] valida y calcula la permutación
//! SOLO prestando datos, y [`permutar`] la aplica. Así quien degrada ante un fallo
//! (`proveedor::rerank_o_pasar`) no pierde la lista densa original si la validación falla.

use super::ajustes::{Ajustes, Modo};
use crate::compat_js::{cortar_utf16, recortar_js};
use crate::error::ErrorReranker;
use std::cmp::Ordering;

/// Un candidato del recall tras la reordenación.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidato<T> {
    /// El candidato original, sin tocar.
    pub elemento: T,
    /// Puntuación del reranker (`rerank_score` en Node): solo los del tramo de precisión;
    /// `None` en la cola y cuando no se reordenó.
    pub rerank_score: Option<f64>,
}

/// Texto que puntúa el reranker de un candidato: `trigger` y, debajo, la lesson recortada a
/// `trunc` unidades UTF-16 (el lift del reranker está en la lesson, no en el trigger).
///
/// Cada parte se recorta con `trim` de JavaScript (el recorte de la lesson va ANTES del
/// `trim`, como en Node, para que un corte que deje espacios al final los quite). Sin
/// lesson queda solo el trigger; sin nada, UN espacio, porque el cross-encoder exige un
/// documento no vacío.
pub fn texto_documento(trigger: &str, lesson: &str, trunc: usize) -> String {
    let t = recortar_js(trigger);
    let l = recortar_js(cortar_utf16(lesson, 0, trunc));
    let texto = if l.is_empty() {
        t.to_string()
    } else {
        format!("{t}\n{l}")
    };
    if texto.is_empty() {
        " ".to_string()
    } else {
        texto
    }
}

/// Número de candidatos que forman el tramo de precisión de una lista de `total`.
pub fn tamano_tramo(total: usize, ajustes: &Ajustes) -> usize {
    ajustes.pool.min(total)
}

/// Compara dos candidatos por puntuación descendente y, a igualdad, por rango denso original
/// ascendente. Es `(s[b] - s[a]) || (a - b)` de Node: un resto de cero (o `-0`) empata y decide
/// el rango.
///
/// Único dueño del comparador: lo usan la puntuación del reranker y la suma RRF, y una copia
/// que tratase distinto el empate (`-0`, restos mínimos) rompería el orden total que evita
/// depender de la estabilidad de la ordenación.
fn comparar_descendente(puntuaciones: &[f64], a: usize, b: usize) -> Ordering {
    let resto = puntuaciones[b] - puntuaciones[a];
    if resto > 0.0 {
        Ordering::Greater
    } else if resto < 0.0 {
        Ordering::Less
    } else {
        a.cmp(&b)
    }
}

/// Permutación de la lista: `orden[i]` es el índice ORIGINAL del candidato que queda en la
/// posición `i`. El tramo de precisión va reordenado y la cola, en su sitio.
///
/// Con 0 o 1 candidatos no hay nada que reordenar y se devuelve la identidad SIN mirar las
/// puntuaciones, como Node (`matches.length <= 1`). Falla si las puntuaciones no cuadran con
/// el tramo o alguna no es finita.
///
/// Por qué se rechazan las no finitas: en Node una `NaN` hace que el comparador no sea un
/// orden y el resultado dependa de la implementación del `sort`; en Rust un comparador
/// incoherente puede incluso abortar la ordenación. El reranker nunca las produce (la
/// sigmoide da [0, 1]), de modo que si aparece una es un fallo del cálculo y lo correcto es
/// degradar al orden denso, no inventar un orden.
///
/// # Errors
///
/// [`ErrorReranker`] si el número de puntuaciones no cuadra con el tramo de precisión o alguna no
/// es finita.
pub fn orden_rerank(
    total: usize,
    puntuaciones: &[f64],
    ajustes: &Ajustes,
) -> Result<Vec<usize>, ErrorReranker> {
    if total <= 1 {
        return Ok((0..total).collect());
    }
    let tramo = tamano_tramo(total, ajustes);
    if puntuaciones.len() != tramo {
        return Err(ErrorReranker::PuntuacionesNoCuadran {
            esperadas: tramo,
            recibidas: puntuaciones.len(),
        });
    }
    if let Some(indice) = puntuaciones.iter().position(|p| !p.is_finite()) {
        return Err(ErrorReranker::PuntuacionNoFinita { indice });
    }
    // Orden por puntuación del reranker; el desempate por rango denso lo hace total, así
    // que el resultado no depende de que la ordenación sea estable.
    let mut por_reranker: Vec<usize> = (0..tramo).collect();
    por_reranker.sort_by(|&a, &b| comparar_descendente(puntuaciones, a, b));
    let mut orden = match ajustes.modo {
        Modo::Replace => por_reranker,
        Modo::Rrf => fusion_por_rango(&por_reranker, ajustes.rrf_k)?,
    };
    orden.extend(tramo..total);
    Ok(orden)
}

/// RRF: fusiona el rango DENSO (la posición original) con el rango del reranker, sumando
/// `1/(k+rango)` de cada uno. No reemplaza el orden denso, así que suaviza el castigo a la
/// serendipia a cambio de leer menos del reranker.
fn fusion_por_rango(por_reranker: &[usize], k: u32) -> Result<Vec<usize>, ErrorReranker> {
    // Con k = 0 el rango 0 daría 1/0 = infinito y el comparador, NaN.
    if k == 0 {
        return Err(ErrorReranker::ConstanteRrfInvalida);
    }
    let k = f64::from(k);
    let mut rango_reranker = vec![0usize; por_reranker.len()];
    for (rango, &indice) in por_reranker.iter().enumerate() {
        rango_reranker[indice] = rango;
    }
    let suma: Vec<f64> = (0..por_reranker.len())
        .map(|i| 1.0 / (k + i as f64) + 1.0 / (k + rango_reranker[i] as f64))
        .collect();
    let mut orden: Vec<usize> = (0..por_reranker.len()).collect();
    orden.sort_by(|&a, &b| comparar_descendente(&suma, a, b));
    Ok(orden)
}

/// Aplica una permutación de [`orden_rerank`] y anota la puntuación de los del tramo.
///
/// `orden` debe ser una permutación de `0..candidatos.len()` (lo es si viene de
/// `orden_rerank` con ese mismo total) y `puntuaciones` las que se le pasaron a esa
/// llamada; los candidatos de la cola no llevan puntuación.
pub fn permutar<T>(candidatos: Vec<T>, orden: &[usize], puntuaciones: &[f64]) -> Vec<Candidato<T>> {
    let mut huecos: Vec<Option<T>> = candidatos.into_iter().map(Some).collect();
    orden
        .iter()
        .filter_map(|&origen| {
            let elemento = huecos.get_mut(origen)?.take()?;
            Some(Candidato {
                elemento,
                rerank_score: puntuaciones.get(origen).copied(),
            })
        })
        .collect()
}

/// `applyRerank` de Node: reordena `candidatos` con las `puntuaciones` del tramo de
/// precisión (una por cada uno de los primeros `min(pool, total)`), dejando la cola intacta.
/// Es [`orden_rerank`] seguido de [`permutar`].
///
/// # Errors
///
/// Los de [`orden_rerank`].
pub fn aplicar_rerank<T>(
    candidatos: Vec<T>,
    puntuaciones: &[f64],
    ajustes: &Ajustes,
) -> Result<Vec<Candidato<T>>, ErrorReranker> {
    let orden = orden_rerank(candidatos.len(), puntuaciones, ajustes)?;
    // Con 0 o 1 candidatos Node no anota nada: la lista vuelve tal cual.
    let anotar = if candidatos.len() <= 1 {
        &[][..]
    } else {
        puntuaciones
    };
    Ok(permutar(candidatos, &orden, anotar))
}

#[cfg(test)]
mod pruebas {
    use super::*;

    fn ajustes(pool: usize, modo: Modo) -> Ajustes {
        Ajustes {
            pool,
            modo,
            ..Ajustes::default()
        }
    }

    fn ids(c: &[Candidato<u32>]) -> Vec<u32> {
        c.iter().map(|x| x.elemento).collect()
    }

    #[test]
    fn replace_reordena_el_tramo_y_respeta_la_cola() {
        let r = aplicar_rerank(
            vec![0u32, 1, 2, 3, 4],
            &[0.1, 0.9, 0.5],
            &ajustes(3, Modo::Replace),
        )
        .unwrap();
        assert_eq!(ids(&r), vec![1, 2, 0, 3, 4]);
        assert_eq!(r[0].rerank_score, Some(0.9));
        assert_eq!(r[3].rerank_score, None);
    }

    #[test]
    fn empate_decide_el_rango_denso() {
        let r = aplicar_rerank(
            vec![0u32, 1, 2],
            &[0.5, 0.5, 0.5],
            &ajustes(3, Modo::Replace),
        )
        .unwrap();
        assert_eq!(ids(&r), vec![0, 1, 2]);
    }

    #[test]
    fn rrf_mezcla_ambos_rangos() {
        // Denso: 0,1,2. Reranker: 2,1,0. Los extremos ganan al centro con k=60
        // (0 y 2 suman igual, 1 suma menos por la convexidad); el empate lo decide el rango denso.
        let r = aplicar_rerank(vec![0u32, 1, 2], &[0.1, 0.5, 0.9], &ajustes(3, Modo::Rrf)).unwrap();
        assert_eq!(ids(&r), vec![0, 2, 1]);
    }

    #[test]
    fn una_lista_corta_no_se_toca_ni_valida() {
        let r = aplicar_rerank(vec![7u32], &[], &Ajustes::default()).unwrap();
        assert_eq!(ids(&r), vec![7]);
        assert_eq!(r[0].rerank_score, None);
        assert!(
            aplicar_rerank(Vec::<u32>::new(), &[1.0], &Ajustes::default())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn pool_mayor_que_la_lista_se_recorta() {
        let r = aplicar_rerank(vec![0u32, 1], &[0.2, 0.8], &ajustes(30, Modo::Replace)).unwrap();
        assert_eq!(ids(&r), vec![1, 0]);
    }

    #[test]
    fn errores_tipados() {
        assert_eq!(
            aplicar_rerank(vec![0u32, 1, 2], &[0.1], &ajustes(3, Modo::Replace)),
            Err(ErrorReranker::PuntuacionesNoCuadran {
                esperadas: 3,
                recibidas: 1
            })
        );
        assert_eq!(
            aplicar_rerank(vec![0u32, 1], &[0.1, f64::NAN], &ajustes(3, Modo::Replace)),
            Err(ErrorReranker::PuntuacionNoFinita { indice: 1 })
        );
        let mut a = ajustes(3, Modo::Rrf);
        a.rrf_k = 0;
        assert_eq!(
            aplicar_rerank(vec![0u32, 1], &[0.1, 0.2], &a),
            Err(ErrorReranker::ConstanteRrfInvalida)
        );
    }

    #[test]
    fn texto_del_documento() {
        assert_eq!(texto_documento("  t ", " l ", 900), "t\nl");
        assert_eq!(texto_documento("t", "", 900), "t");
        assert_eq!(texto_documento("", "", 900), " ");
        assert_eq!(texto_documento("   ", "  ", 900), " ");
        // Recorte antes del trim: «ab » cortado a 3 queda «ab».
        assert_eq!(texto_documento("t", "ab  cd", 3), "t\nab");
        // Sin trigger pero con lesson: empieza por salto de línea, como en Node.
        assert_eq!(texto_documento("", "l", 900), "\nl");
        // Un emoji partido por el corte queda fuera (D-6).
        assert_eq!(texto_documento("t", "a😀", 2), "t\na");
    }
}
