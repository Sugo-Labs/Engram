//! Comparación de lo que DEVUELVE una operación (el resultado de Node frente al de Rust).
//!
//! Tres formas, de la más estricta a la que el catálogo permite para una operación concreta:
//! - [`comparar_valores`]: igualdad EXACTA en profundidad (números como `f64`, textos y listas por
//!   posición; los objetos sin importar el orden de claves, que en JS es de inserción y no
//!   significa nada);
//! - [`similitud_emulada_coincide`]: DA-2, sin cota alguna: el resultado de Rust, con su
//!   similitud sustituida por la que Node calcularía con los vectores redondeados por
//!   `vec_to_json` (ver `da2.rs`), debe ser IDÉNTICO al de Node, bit a bit;
//! - [`vecinos_equivalentes`]: listas de vecinos que solo se diferencian en el orden DENTRO de un
//!   grupo de distancia exactamente igual (DA-1);
//! - [`vecinos_sin_huerfanos`]: DA-3 en los vecinos de lesson: la lista de Node sin sus huérfanos
//!   registrados es prefijo EXACTO de la de Rust.
//!
//! No hay tolerancias numéricas: un número que difiere, o cualquier cosa que no sea un número,
//! sigue siendo diferencia salvo que una divergencia lo DEMUESTRE.

use crate::compat_js::redondear_js;
use crate::json::Valor as Json;

/// Veredicto de comparar dos valores.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Comparacion {
    /// Idénticos.
    Igual,
    /// Distintos; la ruta señala la primera diferencia (`$` es la raíz).
    Distinta(String),
}

/// Compara `node` con `rust` en profundidad, con igualdad exacta de los números.
pub(super) fn comparar_valores(node: &Json, rust: &Json) -> Comparacion {
    match recorrer(node, rust, "$") {
        Some(ruta) => Comparacion::Distinta(ruta),
        None => Comparacion::Igual,
    }
}

/// Primera ruta donde difieren, o `None` si coinciden.
fn recorrer(a: &Json, b: &Json, ruta: &str) -> Option<String> {
    match (a, b) {
        (Json::Numero(x), Json::Numero(y)) => {
            if x == y {
                None
            } else {
                Some(format!("{ruta} (Node {x}, Rust {y})"))
            }
        }
        (Json::Lista(x), Json::Lista(y)) => {
            if x.len() != y.len() {
                return Some(format!(
                    "{ruta} (Node {} elementos, Rust {})",
                    x.len(),
                    y.len()
                ));
            }
            x.iter()
                .zip(y)
                .enumerate()
                .find_map(|(i, (p, q))| recorrer(p, q, &format!("{ruta}[{i}]")))
        }
        (Json::Objeto(x), Json::Objeto(y)) => {
            if x.len() != y.len() {
                return Some(format!(
                    "{ruta} (Node {} claves, Rust {})",
                    x.len(),
                    y.len()
                ));
            }
            for (clave, p) in x.iter() {
                match y.obtener(clave) {
                    None => return Some(format!("{ruta}.{clave} (falta en Rust)")),
                    Some(q) => {
                        if let Some(r) = recorrer(p, q, &format!("{ruta}.{clave}")) {
                            return Some(r);
                        }
                    }
                }
            }
            None
        }
        _ if a == b => None,
        _ => Some(format!("{ruta} (Node {a:?}, Rust {b:?})")),
    }
}

/// DA-2 en un resultado: ¿es el de Node EXACTAMENTE el de Rust con su campo `similarity`
/// sustituido por `emulada` (la similitud calculada como Node, ver `da2.rs`)?
///
/// Exige igualdad de BITS del `f64` en `similarity` (no `==`, que confunde `0.0` con `-0.0`) y
/// que todo lo demás del resultado coincida tal cual. Sin campo `similarity` numérico en
/// alguno de los dos lados, no hay nada que amparar.
pub(super) fn similitud_emulada_coincide(node: &Json, rust: &Json, emulada: f64) -> bool {
    let Some(sim_node) = node.campo("similarity").and_then(Json::como_numero) else {
        return false;
    };
    if sim_node.to_bits() != emulada.to_bits() {
        return false;
    }
    let (Json::Objeto(origen), Some(Json::Numero(_))) = (rust, rust.campo("similarity")) else {
        return false;
    };
    let mut corregido = crate::json::Objeto::new();
    for (clave, valor) in origen.iter() {
        let v = if clave == "similarity" {
            Json::Numero(emulada)
        } else {
            valor.clone()
        };
        corregido.insertar(clave, v);
    }
    comparar_valores(node, &Json::Objeto(corregido)) == Comparacion::Igual
}

/// Pares `[id, bits]` de una lista de vecinos, o `None` si no tiene esa forma.
fn pares(j: &Json) -> Option<Vec<(i64, i64)>> {
    j.como_lista()?
        .iter()
        .map(|p| match p.como_lista()? {
            [id, bits] => Some((id.como_numero()? as i64, bits.como_numero()? as i64)),
            _ => None,
        })
        .collect()
}

/// ¿Son la misma lista de vecinos salvo el orden dentro de cada grupo de distancia exactamente
/// igual (los mismos BITS del `f32`)? Rust ordena los empates por id ascendente (DA-1); Node, por
/// el hueco que ocupó cada vector en `vec0`. Se reordenan los grupos de Node por id y se exige
/// IGUALDAD con la lista de Rust, de modo que si Rust no ordena sus empates por id, también falla.
pub(super) fn vecinos_equivalentes(node: &Json, rust: &Json) -> bool {
    let (Some(n), Some(r)) = (pares(node), pares(rust)) else {
        return false;
    };
    if n.len() != r.len() {
        return false;
    }
    let mut canonica = Vec::with_capacity(n.len());
    let mut i = 0;
    while i < n.len() {
        let mut j = i;
        while j < n.len() && n[j].1 == n[i].1 {
            j += 1;
        }
        let mut grupo = n[i..j].to_vec();
        grupo.sort_unstable_by_key(|p| p.0);
        canonica.extend(grupo);
        i = j;
    }
    canonica == r
}

/// DA-3 en los vecinos de lesson (F-1): ¿es la lista de Rust la de Node SIN sus vectores de lesson
/// huérfanos? Node no une con `memories` al buscar en lesson, así que un huérfano ocupa un sitio
/// entre sus `k`; Rust no lo tiene y completa los `k` con los siguientes vecinos que Node dejó fuera.
///
/// Regla estricta, sin tolerancias: quitando de la lista de Node los ids que Node tiene REGISTRADOS
/// como huérfanos de lesson, lo que queda debe ser PREFIJO exacto de la de Rust (mismos ids, mismos
/// bits de distancia, mismo orden), y Rust no puede devolver más que Node (el `k` es el mismo y los
/// huérfanos solo ocupaban sitio). Exige que haya salido al menos un huérfano: sin ninguno, la
/// diferencia no es de DA-3 y es un fallo. Un id no huérfano que sobre o falte, un bit distinto o un
/// orden distinto no se amparan.
pub(super) fn vecinos_sin_huerfanos(
    node: &Json,
    rust: &Json,
    huerfanos: &std::collections::BTreeSet<i64>,
) -> bool {
    let (Some(n), Some(r)) = (pares(node), pares(rust)) else {
        return false;
    };
    let restantes: Vec<(i64, i64)> = n
        .iter()
        .copied()
        .filter(|(id, _)| !huerfanos.contains(id))
        .collect();
    restantes.len() < n.len() && r.len() <= n.len() && r.starts_with(&restantes)
}

/// ¿Es el resultado un error (`{"error": {...}}`)?
pub(super) fn es_error(j: &Json) -> bool {
    j.campo("error").is_some()
}

/// Texto del campo `mensaje` del error de un resultado, si lo trae.
pub(super) fn mensaje_de_error(j: &Json) -> Option<&str> {
    j.campo("error")?.campo("mensaje")?.como_texto()
}

/// Valor del campo `tipo` del error de un resultado, si lo trae.
pub(super) fn tipo_de_error(j: &Json) -> Option<&str> {
    j.campo("error")?.campo("tipo")?.como_texto()
}

/// ¿Es el resultado de Rust el de Node SIN los vectores de lesson huérfanos? (DA-3, F-1.)
///
/// Para `cobertura_leccion`: Node cuenta en `has_lesson_vectors` los `huerfanos` vectores que
/// deja su `deleteMemory` y Rust no los tiene. Se ampara solo si Rust devuelve EXACTAMENTE lo de
/// Node con ese campo reducido en `huerfanos` (ni uno más ni uno menos) y `coverage_percent`
/// recalculado con la fórmula de Node (`Math.round(n / total * 100)`, derivado del mismo campo:
/// sin recalcularlo, una diferencia amparada dejaría un porcentaje «distinto» inevitable).
/// `total_memories` y cualquier otro campo deben coincidir tal cual. Con `huerfanos == 0` no hay
/// nada que amparar y devuelve `false` (la diferencia sería un fallo real).
pub(super) fn cobertura_sin_huerfanos(node: &Json, rust: &Json, huerfanos: usize) -> bool {
    let (Some(total), Some(con)) = (
        node.campo("total_memories").and_then(Json::como_numero),
        node.campo("has_lesson_vectors").and_then(Json::como_numero),
    ) else {
        return false;
    };
    let esperado = con - huerfanos as f64;
    if huerfanos == 0 || esperado < 0.0 {
        return false;
    }
    let porcentaje = if total > 0.0 {
        redondear_js(esperado / total * 100.0)
    } else {
        0.0
    };
    let Json::Objeto(origen) = node else {
        return false;
    };
    let mut corregido = crate::json::Objeto::new();
    for (clave, valor) in origen.iter() {
        let v = match clave {
            "has_lesson_vectors" => Json::Numero(esperado),
            "coverage_percent" => Json::Numero(porcentaje),
            _ => valor.clone(),
        };
        corregido.insertar(clave, v);
    }
    comparar_valores(&Json::Objeto(corregido), rust) == Comparacion::Igual
}

/// DA-8a en las contradicciones: Node corta los `k` vecinos globales ANTES de descartar las
/// supersedidas; Rust las excluye antes y detecta pares vivos que Node perdía.
///
/// Regla estricta, con el recorte de `pairs` por el máximo de pares (la lista sale ordenada por
/// similitud descendente y cortada, así que un par de más puede desplazar a uno de Node):
/// - `stats` idéntico salvo `total_pairs_detected`, que crece (al menos 1) y nunca baja;
/// - los pares de Node que aparecen en Rust lo hacen idénticos (mismos bits) y en el mismo orden;
/// - lo que Rust trae de más son pares vivos sobre el umbral, y no más que el crecimiento del total
///   (puede ser ninguno si Rust recortó la lista y los nuevos quedaron más abajo del corte);
/// - un par de Node que falta en Rust solo puede ser un desplazado por el recorte: Rust tiene
///   menos pares en la lista que en el total (recortó) y el par desplazado no supera la última
///   similitud que Rust conservó.
///
/// Cualquier otra diferencia no se ampara.
pub(super) fn contradicciones_con_pares_de_mas(node: &Json, rust: &Json) -> bool {
    let lista = |j: &Json| {
        j.campo("pairs")
            .and_then(Json::como_lista)
            .map(<[Json]>::to_vec)
    };
    let (Some(n), Some(r)) = (lista(node), lista(rust)) else {
        return false;
    };
    let (Some(sn), Some(sr)) = (node.campo("stats"), rust.campo("stats")) else {
        return false;
    };
    let total = |s: &Json| s.campo("total_pairs_detected").and_then(Json::como_numero);
    let (Some(tn), Some(tr)) = (total(sn), total(sr)) else {
        return false;
    };
    let crecimiento = tr - tn;
    if crecimiento < 1.0 {
        return false;
    }
    for clave in [
        "total_scanned",
        "topics_with_multiple",
        "similarity_threshold",
    ] {
        match (sn.campo(clave), sr.campo(clave)) {
            (Some(a), Some(b)) if comparar_valores(a, b) == Comparacion::Igual => {}
            _ => return false,
        }
    }
    let similitud = |p: &Json| p.campo("similarity").and_then(Json::como_numero);
    let umbral = sn
        .campo("similarity_threshold")
        .and_then(Json::como_numero)
        .unwrap_or(f64::INFINITY);
    // Los pares de Node, en orden, dentro de la lista de Rust; el resto de Rust son los de más.
    let mut pendientes = n.iter().peekable();
    let mut de_mas = 0.0_f64;
    for p in &r {
        match pendientes.peek() {
            Some(esperado) if comparar_valores(esperado, p) == Comparacion::Igual => {
                pendientes.next();
            }
            _ => {
                if !similitud(p).is_some_and(|s| s >= umbral) {
                    return false;
                }
                de_mas += 1.0;
            }
        }
    }
    // Rust recortó la lista (hay más pares detectados que los que devuelve): los pares de más pueden
    // haber quedado fuera del corte y no verse en `pairs`, solo en el total.
    let recortada = (r.len() as f64) < tr;
    if (de_mas < 1.0 && !recortada) || de_mas > crecimiento {
        return false;
    }
    // Los de Node que faltan: solo desplazados por el recorte de Rust.
    let ultima = r.last().and_then(similitud).unwrap_or(f64::INFINITY);
    pendientes.all(|p| recortada && similitud(p).is_some_and(|s| s <= ultima))
}
