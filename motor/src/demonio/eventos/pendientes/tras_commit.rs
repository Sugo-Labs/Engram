//! Tras guardar un commit se le pregunta al modelo si cumple alguno de los pendientes que más se le
//! parecen. Es el mejor momento: sabe lo que acaba de hacer y la nota no le cuesta otra respuesta.

use super::{
    candidatos, o_nada, parecidos, sesion_de, umbrales, EntornoEvento, Entrada, SIN_REPETIR_MS,
};
use crate::almacen::IdMemoria;
use crate::formato::agenda::nota_tras_commit;
use crate::herramientas::contexto::Base;
use crate::pendientes::avisos::CommitGuardado;
use crate::pendientes::eleccion::{anotar_parecidos, mas_parecidos, Candidato, Exigencia};
use crate::pendientes::{activos, sesion};

/// Cuántos se nombran en la nota.
const SUGERIDOS: usize = 3;

/// La nota; vacía si ninguno se parece bastante o no se puede medir.
pub(in crate::demonio::eventos) fn tras_commit<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
) -> String {
    let commit = entrada.payload.and_then(CommitGuardado::leer);
    match commit {
        Some(c) if activos(e.config) && e.modelo_cargado() => {
            o_nada(e, "tras el commit", decidir(e, entrada, &c))
        }
        _ => String::new(),
    }
}

fn decidir<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
    commit: &CommitGuardado,
) -> Result<String, String> {
    let (Some(contexto), Some(u)) = (sesion_de(entrada), umbrales(e)) else {
        return Ok(String::new());
    };
    let exigencia = Exigencia {
        cerca: u.umbral_ruido,
        lejos: None,
    };
    let texto = |x: crate::error::ErrorAlmacen| x.to_string();
    let recuerdo = e
        .base
        .con(|a| a.leer(|l| sesion::leer(l, &contexto)))
        .map_err(texto)?;
    let mut candidatos = candidatos(e, entrada).map_err(texto)?;
    let reciente = |c: &Candidato| {
        recuerdo
            .vistos
            .get(&c.id())
            .is_some_and(|v| e.ahora.saturating_sub(*v) < SIN_REPETIR_MS)
    };
    candidatos.retain(|c| !reciente(c));
    if candidatos.is_empty() {
        return Ok(String::new());
    }
    let vector = e
        .documentos
        .vector_de_documento(&commit.mensaje)
        .map_err(|x| x.to_string())?;
    let medidos = parecidos(e, &candidatos, &vector, exigencia.minimo()).map_err(texto)?;
    anotar_parecidos(&mut candidatos, &medidos, &exigencia);
    let sugeridos = mas_parecidos(&candidatos, SUGERIDOS);
    if sugeridos.is_empty() {
        return Ok(String::new());
    }
    let ids: Vec<IdMemoria> = sugeridos.iter().map(|c| c.id()).collect();
    e.base
        .con(|a| a.escribir(|t| sesion::anotar_vistos(t, &contexto, &ids)))
        .map_err(texto)?;
    Ok(nota_tras_commit(&sugeridos, commit.en_subagente))
}
