//! Al acabar un turno se mira si el asistente dijo los pendientes que se le dieron y si lo que ha hecho
//! puede cumplir alguno. Lo que devuelve es lo ÚNICO que se le pide en ese cierre: una orden de hablar
//! y la evaluación interna, que pide callar, juntas se estorban.
//!
//! El motor nunca cierra un pendiente: solo pregunta, y pregunta poco (de más a menos fiable: por su
//! número, o con un parecido alto).

use super::{
    candidatos, de_un_programa, o_nada, parecidos, repaso, sesion_de, umbrales, EntornoEvento,
    Entrada, SIN_REPETIR_MS,
};
use crate::almacen::marcas::ContextoDeMarcas;
use crate::almacen::IdMemoria;
use crate::formato::agenda::{orden_de_decirlos, pregunta_de_cierre};
use crate::herramientas::contexto::Base;
use crate::json::Valor;
use crate::pendientes::activos;
use crate::pendientes::avisos::{ids_nombrados, TurnoAcabado};
use crate::pendientes::cercania::Nivel;
use crate::pendientes::eleccion::{anotar_parecidos, mas_parecidos, Candidato, Dicho, Exigencia};
use crate::pendientes::sesion::{self, Dichas, Entrega, Recuerdo};

/// Por cuántos se pregunta en un cierre.
const PREGUNTADOS: usize = 2;

/// Lo que hay que pedirle antes de cerrar; vacío si nada.
pub(in crate::demonio::eventos) fn cierre_turno<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
) -> String {
    let Some(contexto) =
        sesion_de(entrada).filter(|_| activos(e.config) && !de_un_programa(entrada))
    else {
        return String::new();
    };
    let nada = Valor::Nulo;
    let turno = TurnoAcabado::leer(entrada.payload.unwrap_or(&nada));
    o_nada(
        e,
        "al acabar el turno",
        decidir(e, entrada, &contexto, &turno),
    )
}

fn decidir<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
    contexto: &ContextoDeMarcas,
    turno: &TurnoAcabado,
) -> Result<String, String> {
    let recuerdo = e
        .base
        .con(|a| a.leer(|l| sesion::leer(l, contexto)))
        .map_err(|x| x.to_string())?;
    let sin_comprobar = recuerdo
        .dichas
        .as_ref()
        .filter(|d| d.entrega == Entrega::Entregada);
    if sin_comprobar.is_none() && !turno.hizo_algo {
        return Ok(String::new());
    }
    let mut candidatos = candidatos(e, entrada).map_err(|x| x.to_string())?;
    if let Some(dichas) = sin_comprobar {
        let faltan = sin_decir(&candidatos, dichas, turno);
        let entrega = if faltan.is_empty() {
            Entrega::Confirmada
        } else {
            Entrega::Repetida
        };
        e.base
            .con(|a| {
                a.escribir(|t| {
                    // La orden de repetir no lleva el ofrecimiento del repaso.
                    if let (Entrega::Repetida, Some(proyecto)) = (entrega, &recuerdo.repaso) {
                        repaso::retirar(t, contexto, proyecto)?;
                    }
                    sesion::marcar(t, contexto, dichas, entrega)
                })
            })
            .map_err(|x| x.to_string())?;
        if !faltan.is_empty() {
            return Ok(orden_de_decirlos(&faltan, e.ahora));
        }
    }
    if !turno.hizo_algo {
        return Ok(String::new());
    }
    preguntar_por_los_cumplidos(e, contexto, &mut candidatos, &recuerdo, turno)
}

/// Los que le faltan por decir, si no consta que dijera al menos la mitad; vacío si consta. Uno que se
/// ha cerrado en el turno ya no hay que decirlo.
fn sin_decir<'a>(
    candidatos: &'a [Candidato],
    dichas: &Dichas,
    turno: &TurnoAcabado,
) -> Vec<Dicho<'a>> {
    let (nombrados, faltan): (Vec<&Candidato>, Vec<&Candidato>) = candidatos
        .iter()
        .filter(|c| dichas.ids.contains(&c.id()))
        .partition(|c| turno.nombrados.contains(&c.id()));
    if nombrados.len() >= faltan.len() {
        return Vec::new();
    }
    faltan
        .into_iter()
        .map(|candidato| Dicho {
            candidato,
            preguntar: false,
        })
        .collect()
}

fn preguntar_por_los_cumplidos<B: Base>(
    e: &EntornoEvento<'_, B>,
    contexto: &ContextoDeMarcas,
    candidatos: &mut Vec<Candidato>,
    recuerdo: &Recuerdo,
    turno: &TurnoAcabado,
) -> Result<String, String> {
    let dichos: &[IdMemoria] = recuerdo.dichas.as_ref().map_or(&[], |d| &d.ids);
    candidatos.retain(|c| {
        (c.nivel <= Nivel::NacioAqui || dichos.contains(&c.id()))
            && !turno.tocados.contains(&c.id())
            && turno.empezo.is_none_or(|t| c.fila.created_at < t)
            && !ya_preguntado(recuerdo, turno, c.id(), e.ahora)
    });
    if candidatos.is_empty() {
        return Ok(String::new());
    }
    medir_lo_hecho(e, candidatos, turno)?;
    // Nombrarlo manda sobre parecerse, salvo en el turno en que se le mandó nombrarlos todos.
    let acaba_de_decirlos = recuerdo
        .dichas
        .as_ref()
        .filter(|d| d.entrega == Entrega::Entregada);
    let mut nombrados = turno.nombrados.clone();
    if let Some(d) = acaba_de_decirlos {
        nombrados.retain(|id| !d.ids.contains(id));
    }
    nombrados.extend(turno.commits.iter().flat_map(|c| ids_nombrados(c)));
    for c in candidatos.iter_mut() {
        if nombrados.contains(&c.id()) {
            c.parecido = Some(1.0);
        }
    }
    let elegidos = mas_parecidos(candidatos, PREGUNTADOS);
    if elegidos.is_empty() {
        return Ok(String::new());
    }
    let ids: Vec<IdMemoria> = elegidos.iter().map(|c| c.id()).collect();
    e.base
        .con(|a| a.escribir(|t| sesion::anotar_vistos(t, contexto, &ids)))
        .map_err(|x| x.to_string())?;
    Ok(pregunta_de_cierre(&elegidos))
}

/// ¿Se ha preguntado ya por él en esta sesión? Se vuelve a preguntar solo si el turno trae un commit,
/// ha pasado un rato y no se ha sugerido en este mismo turno.
fn ya_preguntado(recuerdo: &Recuerdo, turno: &TurnoAcabado, id: IdMemoria, ahora: i64) -> bool {
    recuerdo.vistos.get(&id).is_some_and(|visto| {
        turno.commits.is_empty()
            || ahora.saturating_sub(*visto) < SIN_REPETIR_MS
            || turno.empezo.is_none_or(|t| *visto >= t)
    })
}

/// Anota en cada candidato lo que se parece a lo hecho: al final de la prosa o a los commits, lo mayor.
/// Sin el modelo cargado no se mide y quedan los nombrados.
fn medir_lo_hecho<B: Base>(
    e: &EntornoEvento<'_, B>,
    candidatos: &mut [Candidato],
    turno: &TurnoAcabado,
) -> Result<(), String> {
    let Some(u) = umbrales(e).filter(|_| e.modelo_cargado()) else {
        return Ok(());
    };
    let exigencia = Exigencia {
        cerca: u.contradicciones,
        lejos: Some(u.contradicciones),
    };
    let commits = turno.commits.join("\n\n");
    let mut mayores = std::collections::HashMap::new();
    for texto in [turno.final_de_la_prosa.as_str(), commits.as_str()] {
        let texto = crate::pendientes::avisos::comienzo(texto.trim());
        if texto.is_empty() {
            continue;
        }
        let vector = e
            .documentos
            .vector_de_documento(texto)
            .map_err(|x| x.to_string())?;
        for (id, p) in
            parecidos(e, candidatos, &vector, exigencia.minimo()).map_err(|x| x.to_string())?
        {
            let mayor = mayores.entry(id).or_insert(p);
            *mayor = p.max(*mayor);
        }
    }
    anotar_parecidos(candidatos, &mayores, &exigencia);
    Ok(())
}
