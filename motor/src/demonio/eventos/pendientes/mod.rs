//! Cuándo se habla de los pendientes: con el primer mensaje del usuario ([`primer_mensaje`]), tras
//! guardar un commit ([`tras_commit`]) y al acabar un turno ([`cierre_turno`]).
//!
//! Aquí se juntan las piezas y nada más: la cercanía, la elección y lo que recuerda la sesión son de
//! [`crate::pendientes`]; la fila y su estado, del almacén; los textos, de [`crate::formato::agenda`].
//! Lo común a los tres momentos está en este fichero: qué pendientes se ven desde la carpeta de la
//! sesión y a cuáles se parece un texto.
//!
//! El parecido solo se mide si el modelo YA está cargado: un hook no espera a que se cargue.
//!
//! Puerta pública (dentro de los eventos): `primer_mensaje`, `tras_commit`, `cierre_turno`,
//! `al_empezar_sesion` y `Hablado`.

mod cierre_turno;
mod primer_mensaje;
#[cfg(test)]
pub(super) mod pruebas;
mod repaso;
mod tras_commit;

use std::collections::{HashMap, HashSet};

pub(super) use cierre_turno::cierre_turno;
pub(super) use primer_mensaje::{primer_mensaje, Hablado};
pub(super) use tras_commit::tras_commit;

use super::arranque::ambito_de_arranque;
use super::{EntornoEvento, Entrada};
use crate::almacen::marcas::ContextoDeMarcas;
use crate::almacen::pendientes::cadena::relevos;
use crate::almacen::pendientes::listar_pendientes;
use crate::almacen::recuperacion::candidatos_similares_entre;
use crate::almacen::IdMemoria;
use crate::error::ErrorAlmacen;
use crate::herramientas::contexto::Base;
use crate::hooks::antigravity::CONVERSACION_DESCONOCIDA;
use crate::json::Valor;
use crate::pendientes::avisos::CAMPO_SIN_PERSONA;
use crate::pendientes::cercania::{DiscoReal, Lugar};
use crate::pendientes::eleccion::{reunir, Candidato};
use crate::pendientes::sesion;
use crate::recall::anclajes::{backend_activo, umbrales_del_backend};
use crate::recall::umbrales_organicos::Umbrales;
use crate::rutas::ajena::carpeta_ajena;

/// Un pendiente por el que se acaba de preguntar no se repite antes de esto.
const SIN_REPETIR_MS: i64 = 10 * 60 * 1000;

/// Superficies de Claude Code que lanza un programa: `sdk-cli`, `sdk-ts`, `sdk-py`.
const SUPERFICIE_DE_PROGRAMA: &str = "sdk-";

/// ¿La sesión la lanzó un programa? Entonces no hay nadie a quien decirle nada, y pedir otra respuesta
/// al cerrar sustituiría a la que el programa está esperando.
fn de_un_programa(entrada: &Entrada<'_>) -> bool {
    entrada
        .client_surface
        .is_some_and(|s| s.starts_with(SUPERFICIE_DE_PROGRAMA))
        || entrada.campo(CAMPO_SIN_PERSONA) == Some(&Valor::Booleano(true))
}

/// Las marcas de la sesión del evento. `None` si no dice cuál es: sin ella no se puede saber qué se
/// ha dicho ya y se repetiría en cada mensaje.
fn sesion_de(entrada: &Entrada<'_>) -> Option<ContextoDeMarcas> {
    let id = entrada
        .campo("session_id")
        .or(entrada.session_id)
        .and_then(Valor::como_texto)
        .filter(|id| *id != CONVERSACION_DESCONOCIDA)?;
    sesion::contexto(id)
}

/// La carpeta de la sesión, si el evento la dice y se puede mirar.
fn carpeta_de<'a>(entrada: &Entrada<'a>) -> Option<&'a str> {
    entrada
        .campo("cwd")
        .and_then(Valor::como_texto)
        .and_then(carpeta_ajena)
}

/// El proyecto de la sesión. Sin carpeta, la del demonio no dice nada de ella: solo cuenta lo que diga
/// el cliente.
fn ambito_de<B: Base>(e: &EntornoEvento<'_, B>, entrada: &Entrada<'_>) -> Option<String> {
    match carpeta_de(entrada) {
        Some(c) => ambito_de_arranque(e, Some(c)),
        None => entrada.client_scope.flatten().map(str::to_owned),
    }
}

/// Todos los pendientes vivos, con su cercanía a la carpeta de la sesión. El disco se mira antes de
/// pedir el almacén.
fn candidatos<B: Base>(
    e: &EntornoEvento<'_, B>,
    entrada: &Entrada<'_>,
) -> Result<Vec<Candidato>, ErrorAlmacen> {
    let lugar = Lugar::nuevo(
        ambito_de(e, entrada).as_deref(),
        carpeta_de(entrada),
        e.herramientas.directorio_personal.as_deref(),
        &DiscoReal,
    );
    let (filas, relevos) = e
        .base
        .con(|a| a.leer(|l| Ok((listar_pendientes(l, None, e.ahora)?, relevos(l)?))))?;
    Ok(reunir(filas, &lugar, relevos))
}

/// Los umbrales del embebedor activo. Sin anclajes no se compara nada: un número escrito a mano no
/// vale para otro modelo.
fn umbrales<B: Base>(e: &EntornoEvento<'_, B>) -> Option<Umbrales> {
    umbrales_del_backend(&backend_activo(e.config), &crate::rutas::datos_de(e.raiz))
}

/// Parecido de cada candidato con `vector`, desde `minimo`.
fn parecidos<B: Base>(
    e: &EntornoEvento<'_, B>,
    candidatos: &[Candidato],
    vector: &[f32],
    minimo: f64,
) -> Result<HashMap<IdMemoria, f64>, ErrorAlmacen> {
    let ids: HashSet<IdMemoria> = candidatos.iter().map(Candidato::id).collect();
    let hallados = e
        .base
        .con(|a| a.leer(|l| candidatos_similares_entre(l, vector, ids.len(), &ids, minimo)))?;
    Ok(hallados.into_iter().map(|c| (c.id, c.similitud)).collect())
}

/// Al empezar una sesión se decide qué se olvida de lo dicho en ella. Un fallo no frena el arranque.
pub(super) fn al_empezar_sesion<B: Base>(e: &EntornoEvento<'_, B>, id: &str, origen: Option<&str>) {
    let Some(contexto) = sesion::contexto(id) else {
        return;
    };
    let hecho = e
        .base
        .con(|a| a.escribir(|t| sesion::al_empezar(t, &contexto, origen)));
    if let Err(x) = hecho {
        e.avisar(format!("[pendientes] al empezar la sesión: {x}"));
    }
}

/// El texto de un paso de los pendientes; un fallo lo deja vacío y anotado: ningún hook se rompe por
/// ellos.
fn o_nada<B: Base>(e: &EntornoEvento<'_, B>, paso: &str, hecho: Result<String, String>) -> String {
    hecho.unwrap_or_else(|m| {
        e.avisar(format!("[pendientes] {paso}: {m}"));
        String::new()
    })
}
