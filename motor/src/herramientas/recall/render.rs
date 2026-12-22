//! El texto que recibe el agente: la tarjeta del MISS o el render ESCALONADO (cupo de completos,
//! dedup de la sesión, cabecera única, banda adaptativa) con los puentes del grafo debajo. El plan
//! de niveles y el render los pone `formato::spark`; los puentes, `almacen::recuperacion` y
//! `formato::colmena`.
//!
//! Puerta pública (del módulo): [`Render`], [`tarjeta_miss`], [`escalonado`].

use super::argumentos::Peticion;
use crate::almacen::modelo::TIPO_PENDIENTE;
use crate::almacen::pendientes::cadena::lo_que_falta;
use crate::almacen::recuperacion::{puentes, OpcionesPuentes, Puentes};
use crate::almacen::IdMemoria;
use crate::formato::colmena::render_puentes;
use crate::formato::spark::{
    planificar_niveles, render_bloque, Banda, Nivel, OpcionesRender, RepartoPorNota, Spark,
};
use crate::herramientas::{Base, Contexto};
use crate::json::numero_a_texto;
use crate::recall::respuesta::FilaRecall;

/// Un render con lo que el canario necesita de él.
pub(super) struct Render {
    /// El texto (sin la sección de la colmena, que se anexa después).
    pub texto: String,
    /// Nivel de cada fila, en su orden.
    pub niveles: Vec<Nivel>,
    /// La banda aplicada, si el render adaptativo estaba activo.
    pub banda: Option<Banda>,
    /// `(pares, hacia fuera)` de los puentes, si se calcularon.
    pub puentes: Option<(usize, usize)>,
}

/// La tarjeta del recall sin resultados locales: título en negrita y el aviso PEGADO debajo (la
/// tarjeta colapsada del IDE corta la segunda línea si va separada).
pub(super) fn tarjeta_miss(consulta: &str, umbral: f64) -> String {
    format!(
        "**🧠 SUGO Engram — 0 Sparks**\nSin coincidencias para «{consulta}» (threshold {}). Prueba a bajar `threshold` o reformular la query.",
        numero_a_texto(umbral)
    )
}

/// ¿Se reparte entero/índice por la nota del reordenador? Solo si en ESTA llamada puntuó de verdad
/// (alguna nota) y el límite no es del llamante ni 0: un `full_limit` explícito manda por posición
/// (como siempre) y 0 es «todos enteros» (también el preset `max` y `ENGRAM_FULL_LIMIT=0`).
fn reparte_por_nota(p: &Peticion, notas: &[Option<f64>]) -> bool {
    !p.limite_explicito && p.limite_completos > 0.0 && notas.iter().any(Option::is_some)
}

/// Render escalonado de `filas` (no vacías) y, si están encendidos, los puentes del primario.
/// `notas` son las del reordenador por fila (vacías si no puntuó); el reparto lo decide
/// [`planificar_niveles`], aquí solo se le entregan.
pub(super) fn escalonado<B: Base>(
    cx: &mut Contexto<'_, B>,
    p: &Peticion,
    filas: &[FilaRecall],
    notas: &[Option<f64>],
) -> Render {
    let e = &cx.entorno.recall;
    let por_nota = reparte_por_nota(p, notas);
    // La banda solo con escalonado activo: con `full_limit` 0 (todo completo) el agente pidió el
    // máximo y no se recorta. El reparto por nota la sustituye (una sola regla de forma).
    let banda = (e.render_adaptativo && p.limite_completos > 0.0 && !por_nota).then_some(e.banda);
    let servidos = (!p.sin_dedup).then(|| cx.sesion.servidos());
    let sparks = sparks_de(cx, filas);
    let mut opciones = OpcionesRender {
        detallado: true,
        // Satura: un cupo mayor que `u32` es «todos completos», igual que en Node.
        limite_completos: Some(p.limite_completos.min(f64::from(u32::MAX)) as u32),
        servidos: servidos.as_ref(),
        cabecera_compacta: cx.sesion.cabecera_mostrada(),
        niveles: None,
        banda,
        reparto: por_nota.then_some(RepartoPorNota {
            notas,
            umbral: e.nota_minima_completo,
        }),
    };
    let niveles = planificar_niveles(&sparks, &opciones);
    opciones.niveles = Some(&niveles);
    let mut texto = render_bloque(&sparks, &opciones, &e.formato, cx.ahora as f64);
    let mut recuento = None;
    if e.puentes {
        let p = puentes_del_primario(cx, filas);
        let extra = render_puentes(&(&p).into());
        if !extra.is_empty() {
            texto.push('\n');
            texto.push_str(&extra);
        }
        recuento = Some((p.pares.len(), p.hacia_fuera.len()));
    }
    Render {
        texto,
        niveles,
        banda,
        puentes: recuento,
    }
}

/// Las filas como las pinta el render, con lo que falta para que toque cada pendiente. Sin ese dato la
/// pendiente se pinta igual: un fallo queda en el registro.
fn sparks_de<B: Base>(cx: &mut Contexto<'_, B>, filas: &[FilaRecall]) -> Vec<Spark> {
    let mut sparks: Vec<Spark> = filas.iter().map(FilaRecall::a_spark).collect();
    for s in &mut sparks {
        let Some(id) = s.id.filter(|_| s.tipo.as_deref() == Some(TIPO_PENDIENTE)) else {
            continue;
        };
        match cx.base.con(|a| a.leer(|l| lo_que_falta(l, id))) {
            Ok(Some(f)) => (s.condicion, s.esperando_a) = (f.condicion, f.esperando_a),
            Ok(None) => {}
            Err(e) => cx
                .efectos
                .registro
                .push(format!("[engram] recall sin lo que falta de #{id}: {e}")),
        }
    }
    sparks
}

/// Los puentes del ranking PRIMARIO (las expansiones ya llegan con su puente rotulado). Son
/// metadato opcional: un fallo deja los puentes vacíos (Node lo tragaba en silencio; aquí además
/// queda en el registro).
fn puentes_del_primario<B: Base>(cx: &mut Contexto<'_, B>, filas: &[FilaRecall]) -> Puentes {
    let ids: Vec<IdMemoria> = filas
        .iter()
        .filter(|f| f.es_primaria())
        .map(|f| f.memoria.id)
        .collect();
    match cx
        .base
        .con(|a| a.leer(|l| puentes(l, &ids, &OpcionesPuentes::default())))
    {
        Ok(p) => p,
        Err(e) => {
            cx.efectos
                .registro
                .push(format!("[engram] puentes del recall omitidos: {e}"));
            Puentes::default()
        }
    }
}
