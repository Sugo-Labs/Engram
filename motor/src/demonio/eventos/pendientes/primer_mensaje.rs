//! Con el primer mensaje del usuario se le dicen los pendientes que tocan en su carpeta, una vez por
//! sesión. Después, solo contexto para el modelo: a cuáles se parece lo que pide (si el primer mensaje
//! era un saludo o el modelo de parecidos aún no estaba cargado) y, tras compactar, la lista otra vez. Si
//! se compactó antes de que el asistente llegara a decirlos, se dicen de nuevo.
//!
//! Nunca se dicen si no hay nadie delante: ni en una sesión lanzada por un programa ni en un turno que
//! escribe el propio cliente.

use std::path::Path;

use super::{
    ambito_de, candidatos, carpeta_de, o_nada, parecidos, repaso, sesion_de, umbrales,
    EntornoEvento, Entrada,
};
use crate::almacen::marcas::ContextoDeMarcas;
use crate::almacen::pendientes::estado::{anotar_comprobadas, anotar_dichas};
use crate::almacen::IdMemoria;
use crate::compat_js::{longitud_utf16, recortar_js};
use crate::formato::agenda::{render_parecidos, render_primer_mensaje, render_tras_compactar};
use crate::herramientas::contexto::Base;
use crate::hooks::palabras_usuario::lo_escribe_el_cliente;
use crate::json::Valor;
use crate::pendientes::activos;
use crate::pendientes::avisos::{comienzo, CAMPO_SIN_PERSONA};
use crate::pendientes::eleccion::{
    anotar_parecidos, anotar_sin_decir, conviene_medir_parecido, elegir, mas_parecidos, Candidato,
    Exigencia,
};
use crate::pendientes::sesion::{self, Entrega, Recuerdo};

/// Superficies de Claude Code que lanza un programa: `sdk-cli`, `sdk-ts`, `sdk-py`.
const SUPERFICIE_DE_PROGRAMA: &str = "sdk-";
/// Un mensaje más corto («hola», «sigue») no dice de qué va: compararlo solo daría ruido.
const MENSAJE_COMPARABLE: usize = 25;
/// Cuántos parecidos se dan cuando la lista ya se dijo.
const PARECIDOS_VISIBLES: usize = 5;

/// Lo que se le ha dado al modelo con el mensaje.
#[derive(Debug, Default)]
pub(in crate::demonio::eventos) struct Hablado {
    /// El texto; vacío si no hay nada.
    pub(in crate::demonio::eventos) texto: String,
    /// Los que ya van dichos en él: nadie más debe avisar de ellos en este mensaje.
    pub(in crate::demonio::eventos) dichos: Vec<IdMemoria>,
}

/// Lo que toca con este mensaje.
pub(in crate::demonio::eventos) fn primer_mensaje<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
) -> Hablado {
    let mut dichos = Vec::new();
    let texto = match con_alguien_delante(e, entrada) {
        Some((contexto, mensaje)) => o_nada(
            e,
            "primer mensaje",
            decidir(e, entrada, &contexto, mensaje, &mut dichos),
        ),
        None => String::new(),
    };
    if texto.is_empty() {
        dichos.clear();
    }
    Hablado { texto, dichos }
}

/// Las marcas de la sesión y el mensaje, si lo ha escrito una persona.
fn con_alguien_delante<'a, B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'a>,
) -> Option<(ContextoDeMarcas, &'a str)> {
    let de_programa = entrada
        .client_surface
        .is_some_and(|s| s.starts_with(SUPERFICIE_DE_PROGRAMA))
        || entrada.campo(CAMPO_SIN_PERSONA) == Some(&Valor::Booleano(true));
    if de_programa || !activos(e.config) {
        return None;
    }
    let mensaje = recortar_js(entrada.campo("prompt")?.como_texto()?);
    if mensaje.is_empty() || lo_escribe_el_cliente(mensaje) {
        return None;
    }
    Some((sesion_de(entrada)?, mensaje))
}

fn decidir<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
    contexto: &ContextoDeMarcas,
    mensaje: &str,
    dichos: &mut Vec<IdMemoria>,
) -> Result<String, String> {
    let recuerdo = e
        .base
        .con(|a| a.leer(|l| sesion::leer(l, contexto)))
        .map_err(|x| x.to_string())?;
    // Se compactó con la lista entregada y sin constancia de que la dijera: el usuario no la ha oído.
    let se_corto = recuerdo.falta_contexto
        && recuerdo
            .dichas
            .as_ref()
            .is_some_and(|d| d.entrega == Entrega::Entregada);
    if recuerdo.dichas.is_none() || se_corto {
        decirlos(e, entrada, contexto, mensaje, &recuerdo, dichos)
    } else if recuerdo.falta_contexto {
        devolver_la_lista(e, entrada, contexto)
    } else if recuerdo.falta_parecido && se_puede_comparar(e, mensaje) {
        decir_a_cuales_se_parece(e, entrada, contexto, mensaje)
    } else {
        Ok(String::new())
    }
}

fn se_puede_comparar<B: Base>(e: &EntornoEvento<'_, B>, mensaje: &str) -> bool {
    longitud_utf16(mensaje) >= MENSAJE_COMPARABLE && e.modelo_cargado()
}

/// Anota en los candidatos cuánto se parecen al mensaje. `false` si no se ha podido medir.
fn comparar_con<B: Base>(
    e: &EntornoEvento<'_, B>,
    candidatos: &mut [Candidato],
    mensaje: &str,
) -> bool {
    let Some(u) = umbrales(e) else {
        return false;
    };
    let exigencia = Exigencia {
        cerca: u.base,
        lejos: Some(u.contradicciones),
    };
    let medidos = e
        .consultas
        .vector_de_consulta(comienzo(mensaje))
        .map_err(|x| x.to_string())
        .and_then(|v| parecidos(e, candidatos, &v, exigencia.minimo()).map_err(|x| x.to_string()));
    match medidos {
        Ok(m) => {
            anotar_parecidos(candidatos, &m, &exigencia);
            true
        }
        // Sin parecido se dicen igual, por su orden.
        Err(m) => {
            e.avisar(format!("[pendientes] parecido con el mensaje: {m}"));
            false
        }
    }
}

fn nombre_de_carpeta<'a>(entrada: &Entrada<'a>) -> Option<&'a str> {
    Path::new(carpeta_de(entrada)?).file_name()?.to_str()
}

fn decirlos<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
    contexto: &ContextoDeMarcas,
    mensaje: &str,
    recuerdo: &Recuerdo,
    dichos: &mut Vec<IdMemoria>,
) -> Result<String, String> {
    let mut candidatos = candidatos(e, entrada).map_err(|x| x.to_string())?;
    if let Some(d) = &recuerdo.dichas {
        anotar_sin_decir(&mut candidatos, &d.ids);
    }
    let conviene = conviene_medir_parecido(&candidatos, e.ahora);
    let medido =
        conviene && se_puede_comparar(e, mensaje) && comparar_con(e, &mut candidatos, mensaje);
    let proyecto = repaso::proyecto(ambito_de(e, entrada).as_deref());
    let ofrecido = if recuerdo.repaso.is_some() {
        // Se ofreció con la lista que no llegó a decir: tampoco se ha oído.
        None
    } else {
        e.base
            .con(|a| a.leer(|l| repaso::ofrecido_en(l, &proyecto)))
            .map_err(|x| x.to_string())?
    };
    let eleccion = elegir(&candidatos, e.ahora, ofrecido);
    let texto = render_primer_mensaje(&eleccion, nombre_de_carpeta(entrada), e.ahora);
    dichos.extend(eleccion.dichos.iter().map(|d| d.candidato.id()));
    let por_comprobar: Vec<IdMemoria> = eleccion.para_ti.iter().map(|c| c.id()).collect();
    let ofrece_repaso = eleccion.repaso.is_some();
    // Se marca antes de decirlos: si no se pudiera, se repetirían con cada mensaje.
    e.base
        .con(|a| {
            a.escribir(|t| {
                anotar_dichas(t, dichos)?;
                anotar_comprobadas(t, &por_comprobar)?;
                if ofrece_repaso {
                    repaso::ofrecer(t, contexto, &proyecto, e.ahora)?;
                }
                sesion::contexto_repuesto(t, contexto)?;
                sesion::entregar(t, contexto, dichos, conviene && !medido)
            })
        })
        .map_err(|x| x.to_string())?;
    Ok(texto)
}

fn devolver_la_lista<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
    contexto: &ContextoDeMarcas,
) -> Result<String, String> {
    let candidatos = candidatos(e, entrada).map_err(|x| x.to_string())?;
    e.base
        .con(|a| a.escribir(|t| sesion::contexto_repuesto(t, contexto)))
        .map_err(|x| x.to_string())?;
    // Aquí no se ofrece nada: la fecha de hoy calla el repaso.
    let eleccion = elegir(&candidatos, e.ahora, Some(e.ahora));
    Ok(render_tras_compactar(
        &eleccion,
        nombre_de_carpeta(entrada),
        e.ahora,
    ))
}

fn decir_a_cuales_se_parece<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
    contexto: &ContextoDeMarcas,
    mensaje: &str,
) -> Result<String, String> {
    let mut candidatos = candidatos(e, entrada).map_err(|x| x.to_string())?;
    comparar_con(e, &mut candidatos, mensaje);
    e.base
        .con(|a| a.escribir(|t| sesion::parecido_mirado(t, contexto)))
        .map_err(|x| x.to_string())?;
    Ok(render_parecidos(&mas_parecidos(
        &candidatos,
        PARECIDOS_VISIBLES,
    )))
}
