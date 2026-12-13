//! Propiedad 2, RUIDO: insertar distractores irrelevantes (con formato real trigger→lesson) no
//! debe cambiar el top-3 de las consultas del dominio.
//!
//! Los distractores entran con `force` en el sentido de Node: sin lint ni aviso de duplicado, que
//! son políticas de la captura y aquí estorbarían; se insertan por [`Sesion::insertar`], la misma
//! alta que usa `remember`.
//!
//! Puerta pública: [`comprobar`].

use super::informe::Veredicto;
use super::sesion::{ids, Sesion};
use crate::almacen::memorias::NuevaMemoria;
use crate::compat_js::cortar_utf16;

const CONSULTAS: [&str; 4] = [
    "cómo se calcula la recencia con power law",
    "qué threshold de similitud usar para deduplicar memorias",
    "el indexer embebe solo el trigger o también la lesson",
    "el boost del ranking por topic",
];

/// Distractores (trigger, lesson): temas ajenos al dominio del corpus.
const DISTRACTORES: [(&str, &str); 3] = [
    (
        "el perro corre por la playa al atardecer persiguiendo gaviotas",
        "las gaviotas se agrupan con viento del oeste",
    ),
    (
        "receta de bizcocho de limón esponjoso para el desayuno",
        "batir las claras a punto de nieve da más volumen",
    ),
    (
        "cómo podar un rosal en otoño para que florezca bien en primavera",
        "cortar sobre una yema hacia fuera favorece la forma",
    ),
];

/// Origen con el que se etiquetan los distractores.
const ORIGEN: &str = "test-metamorphic";

fn lista(ids: &[i64]) -> String {
    format!(
        "[{}]",
        ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
    )
}

/// Comprueba la propiedad.
///
/// # Errors
/// El mensaje del fallo del almacén, del embebedor o del recall.
pub fn comprobar(s: &mut Sesion<'_>) -> Result<Veredicto, String> {
    let mut antes = Vec::new();
    for q in CONSULTAS {
        antes.push(ids(&s.recuperar_top(q, 3)?));
    }
    for (trigger, lesson) in DISTRACTORES {
        s.insertar(NuevaMemoria {
            trigger: trigger.to_owned(),
            lesson: lesson.to_owned(),
            evidence: Some("distractor metamórfico (ruido)".to_owned()),
            origin: Some(ORIGEN.to_owned()),
            ..NuevaMemoria::default()
        })?;
    }
    let (mut cumplen, mut total) = (0, 0);
    let mut notas = Vec::new();
    for (q, previo) in CONSULTAS.iter().zip(&antes) {
        let despues = ids(&s.recuperar_top(q, 3)?);
        total += 1;
        if &despues == previo {
            cumplen += 1;
        } else {
            notas.push(format!(
                "\"{}…\": {} → {}",
                cortar_utf16(q, 0, 38),
                lista(previo),
                lista(&despues)
            ));
        }
    }
    Ok(Veredicto {
        nombre: "2. RUIDO · distractores off-topic no cambian el top-3",
        cumplen,
        total,
        notas,
    })
}
