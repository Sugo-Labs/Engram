//! Las tres ramas del recall manual de Node: experimento activo (dos brazos intercalados por
//! team-draft), reranker (pool amplio, reordenado del primario y recorte a `top_k`) y la llamada
//! simple. Cada regla la pone su dueño: la compuerta y el reordenado, `reranker`; el intercalado y
//! qué es primario, `recall::intercalado`; el ranking, `recall::recuperar`. Aquí solo se componen.
//!
//! Puerta pública (del módulo): [`Coincidencias`], [`buscar`].

use super::argumentos::Peticion;
use super::comun::{brazo, entrelazar_brazos, recuperar_con_vector};
use crate::almacen::experimentos;
use crate::herramientas::{Base, Contexto};
use crate::json::{Objeto, Valor};
use crate::recall::respuesta::FilaRecall;
use crate::recall::{ConsultaPorPalabras, OpcionesRecall, PorPalabras};
use crate::reranker::proveedor::rerank_o_pasar;
use crate::reranker::resolver_compuerta;
use std::num::NonZeroUsize;

/// Lo que devuelve la búsqueda: las filas a pintar (primario y, detrás, las expansiones) y la
/// telemetría de la rama para el canario.
pub(super) struct Coincidencias {
    /// Filas en el orden del render.
    pub filas: Vec<FilaRecall>,
    /// Nota del reordenador de cada fila, en su orden. Vacía si NO puntuó en esta llamada
    /// (apagado, sin modelo, presupuesto agotado, experimento): entonces el render reparte por
    /// posición. Con `None` en la cola que no lee y en las expansiones.
    pub notas: Vec<Option<f64>>,
    /// `{applied, pool, ms}` si corrió el reranker.
    pub rerank: Option<Objeto>,
    /// `{exp_id, exp_name, teams}` si había experimento.
    pub experimento: Option<Objeto>,
}

/// Recupera por la rama que toque.
///
/// # Errors
/// El mensaje para el cliente (sin el prefijo `recall: `) de un fallo del almacén o de una opción.
pub(super) fn buscar<B: Base>(
    cx: &mut Contexto<'_, B>,
    p: &Peticion,
    vector: &[f32],
) -> Result<Coincidencias, String> {
    let activo = cx
        .base
        .con(|a| a.leer(experimentos::activo))
        .map_err(|e| e.mensaje_cliente())?;
    let e = &cx.entorno.recall;
    let reordenar = resolver_compuerta(p.rerank, e.reranker_activo, activo.is_some());
    if let Some(exp) = activo {
        return experimento(cx, p, vector, &exp);
    }
    if !reordenar {
        return Ok(Coincidencias {
            filas: una(cx, p, vector, &p.opciones)?,
            notas: Vec::new(),
            rerank: None,
            experimento: None,
        });
    }
    // Costura del pool (la de Node): el reranker necesita al menos su tramo de candidatos y el
    // recall manual devuelve `top_k`; se pide un pool amplio y se recorta DESPUÉS de reordenar.
    // Las expansiones se calculan dentro del motor sobre el orden denso del pool (matiz aceptado
    // en Node) y se conservan tal cual.
    let top_k = p.opciones.top_k.unwrap_or(e.motor.top_k());
    let pool = NonZeroUsize::new(top_k.get().max(e.ajustes_rerank.pool)).unwrap_or(top_k);
    let opciones = OpcionesRecall {
        top_k: Some(pool),
        ..p.opciones.clone()
    };
    let (mut primario, mut expansiones): (Vec<FilaRecall>, Vec<FilaRecall>) =
        una(cx, p, vector, &opciones)?
            .into_iter()
            .partition(FilaRecall::es_primaria);
    let anadidas = anadir_por_palabras(cx, p, vector, &opciones, &mut primario);
    let n = primario.len();
    let r = rerank_o_pasar(
        cx.reranker,
        &p.consulta,
        primario,
        &anadidas.ajustes(&cx.entorno.recall.ajustes_rerank),
    );
    if let Some(aviso) = r.aviso {
        cx.efectos.registro.push(aviso);
    }
    let mut meta = Objeto::new();
    meta.insertar("applied", Valor::Booleano(r.aplicado));
    meta.insertar("pool", Valor::Numero(n as f64));
    meta.insertar("ms", Valor::Numero(r.ms as f64));
    // `aplicado` es la señal de «ha puntuado»: degradado o con 0-1 candidatos no hay notas y el
    // render cae al reparto por posición.
    let mut notas = Vec::new();
    let mut filas = Vec::new();
    for c in anadidas.recortar(r.lista).into_iter().take(top_k.get()) {
        notas.push(c.rerank_score);
        filas.push(c.elemento);
    }
    // Una añadida por palabras puede ser también vecina en el grafo: sale una vez, en el primario.
    expansiones.retain(|e| filas.iter().all(|f| f.memoria.id != e.memoria.id));
    filas.extend(expansiones);
    if r.aplicado {
        notas.resize(filas.len(), None);
    } else {
        notas.clear();
    }
    Ok(Coincidencias {
        filas,
        notas,
        rerank: Some(meta),
        experimento: None,
    })
}

/// Añade al primario los candidatos por palabras, si están encendidos. Es un extra: si falla, el
/// recall sigue sin ellos y queda en el registro.
fn anadir_por_palabras<B: Base>(
    cx: &mut Contexto<'_, B>,
    p: &Peticion,
    vector: &[f32],
    opciones: &OpcionesRecall,
    primario: &mut Vec<FilaRecall>,
) -> PorPalabras {
    let ajustes = &cx.entorno.recall.ajustes_rerank;
    if ajustes.palabras == 0 {
        return PorPalabras::default();
    }
    let consulta = ConsultaPorPalabras {
        texto: &p.consulta,
        vector,
        filtros: opciones.filtros(),
    };
    let hecho = cx
        .base
        .con(|a| a.leer(|l| PorPalabras::anadir(l, &consulta, primario, ajustes)));
    hecho.unwrap_or_else(|e| {
        cx.efectos
            .registro
            .push(format!("[engram] recall sin candidatos por palabras: {e}"));
        PorPalabras::default()
    })
}

/// Juez continuo: los dos brazos (`{...options, ...arm}`) recuperan con la MISMA consulta, sus
/// primarios se intercalan por team-draft con la semilla de la consulta y detrás van las
/// expansiones del statu quo (brazo A). Los equipos viajan solo al canario. La mecánica es de
/// [`super::comun`] (la comparte el canario del hook de turno).
fn experimento<B: Base>(
    cx: &mut Contexto<'_, B>,
    p: &Peticion,
    vector: &[f32],
    exp: &Valor,
) -> Result<Coincidencias, String> {
    let a = una(cx, p, vector, &brazo(&p.opciones_js, exp, "armA"))?;
    let b = una(cx, p, vector, &brazo(&p.opciones_js, exp, "armB"))?;
    let e = entrelazar_brazos(a, b, &p.consulta, exp);
    Ok(Coincidencias {
        filas: e.filas,
        notas: Vec::new(),
        rerank: None,
        experimento: Some(e.meta),
    })
}

/// Una llamada al motor con el vector ya calculado (Node no le pasaba el texto de la consulta:
/// sin `query_text`, el léxico del RRF y de la profundidad no corre). Lo que el motor degradó va
/// al registro.
fn una<B: Base>(
    cx: &mut Contexto<'_, B>,
    p: &Peticion,
    vector: &[f32],
    opciones: &OpcionesRecall,
) -> Result<Vec<FilaRecall>, String> {
    let r = recuperar_con_vector(
        cx.base,
        vector,
        &p.consulta,
        opciones,
        &cx.entorno.recall.motor,
        cx.ahora,
    )?;
    if r.avisos.alguno() {
        cx.efectos
            .registro
            .push(format!("[engram] recall degradado: {}", r.avisos));
    }
    Ok(r.filas)
}
