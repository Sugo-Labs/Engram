//! `admin.pendientes`: la lista de pendientes para las pantallas (Panel y VS Code). Constructor único
//! de esos datos: lo comparte `GET /api/pendientes`.
//!
//! Las pantallas no recalculan nada: qué está vencido, pospuesto o en espera, y de quién, sale de
//! aquí ya resuelto. El agrupado por proyecto y el orden son los de `pending list`, y las señales de
//! límite de uso no se enseñan porque no son encargos de nadie.
//!
//! Puerta pública: [`pendientes`] y, dentro del demonio, [`lista`].

use crate::almacen::modelo::Pendiente;
use crate::almacen::pendientes::cierre::{listar_cerradas, PendienteCerrada};
use crate::almacen::pendientes::listar_pendientes;
use crate::almacen::IdMemoria;
use crate::compat_js::ahora_ms;
use crate::demonio::reparto::{Peticion, Resultado};
use crate::error::{ErrorAlmacen, ErrorTuberia};
use crate::formato::agenda::otros_ambitos;
use crate::herramientas::agenda::pendientes::{las_que_no_tocan_al_final, CERRADOS_VISIBLES};
use crate::herramientas::Base;
use crate::json::{objeto, Valor};
use crate::vocabulario::clave_de_ambito;
use std::collections::HashMap;

fn texto(v: Option<&str>) -> Valor {
    v.map_or(Valor::Nulo, |t| Valor::Texto(t.to_owned()))
}

fn instante(v: Option<i64>) -> Valor {
    v.map_or(Valor::Nulo, |ms| Valor::Numero(ms as f64))
}

/// El detalle propio: sin él, el almacén guarda el título en su lugar y repetirlo no enseña nada.
fn detalle(titulo: &str, leccion: &str) -> Valor {
    texto((leccion != titulo).then_some(leccion))
}

fn vivo(f: &Pendiente, titulos: &HashMap<IdMemoria, String>, ahora: i64) -> Valor {
    let esperando_a = f.esperando_a.map_or(Valor::Nulo, |id| {
        objeto([
            ("id", id.a_json()),
            ("titulo", texto(titulos.get(&id).map(String::as_str))),
        ])
    });
    objeto([
        ("id", f.id.a_json()),
        ("titulo", Valor::Texto(f.trigger.clone())),
        ("detalle", detalle(&f.trigger, &f.lesson)),
        ("espera", Valor::Texto(f.espera.como_texto().to_owned())),
        ("vence", instante(f.due_at)),
        (
            "vencido",
            Valor::Booleano(f.due_at.is_some_and(|d| d <= ahora)),
        ),
        // Solo mientras sigue pospuesto: pasado su día ya es un pendiente normal.
        (
            "pospuesto_hasta",
            instante(f.pospuesta_hasta.filter(|_| f.pospuesta_en(ahora))),
        ),
        ("veces_dicho", Valor::Numero(f.veces_dicha as f64)),
        ("creado", Valor::Numero(f.created_at as f64)),
        ("cambiado", Valor::Numero(f.updated_at as f64)),
        ("origen", texto(f.carpeta_origen.as_deref())),
        (
            "apuntado_por",
            texto(
                f.generated_by_client
                    .as_deref()
                    .or(f.generated_by_model.as_deref()),
            ),
        ),
        ("condicion", texto(f.condicion.as_deref())),
        ("esperando_a", esperando_a),
    ])
}

fn cerrado(c: &PendienteCerrada) -> Valor {
    objeto([
        ("id", c.id.a_json()),
        ("titulo", Valor::Texto(c.trigger.clone())),
        ("detalle", detalle(&c.trigger, &c.lesson)),
        ("proyecto", texto(c.project_scope.as_deref())),
        ("como", Valor::Texto(c.cierre.como_texto().to_owned())),
        ("prueba", texto(c.prueba.as_deref())),
        ("cerrado_por", texto(c.cerrada_por.as_deref())),
        ("cerrado_en", Valor::Numero(c.cerrada_en as f64)),
    ])
}

/// Los vivos agrupados por proyecto (sin proyecto, al final y con `nombre` nulo) y los últimos
/// cerrados.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub(in crate::demonio) fn lista<B: Base>(base: &B, ahora: i64) -> Result<Valor, ErrorAlmacen> {
    let (mut vivos, cerrados) = base.con(|a| {
        a.leer(|l| {
            Ok((
                listar_pendientes(l, None, ahora)?,
                listar_cerradas(l, CERRADOS_VISIBLES)?,
            ))
        })
    })?;
    vivos.retain(|f| !f.es_senal_de_limite());
    let titulos: HashMap<IdMemoria, String> =
        vivos.iter().map(|f| (f.id, f.trigger.clone())).collect();
    let mut nombres: Vec<Option<String>> = otros_ambitos(&vivos, None)
        .into_iter()
        .map(|g| Some(g.ambito))
        .collect();
    nombres.push(None);
    let proyectos = nombres
        .into_iter()
        .filter_map(|nombre| {
            let clave = clave_de_ambito(nombre.as_deref());
            let mut filas: Vec<Pendiente> = vivos
                .iter()
                .filter(|f| clave_de_ambito(f.project_scope.as_deref()) == clave)
                .cloned()
                .collect();
            if filas.is_empty() {
                return None;
            }
            las_que_no_tocan_al_final(&mut filas, |f| f, ahora);
            Some(objeto([
                ("nombre", texto(nombre.as_deref())),
                (
                    "pendientes",
                    Valor::Lista(filas.iter().map(|f| vivo(f, &titulos, ahora)).collect()),
                ),
            ]))
        })
        .collect();
    Ok(objeto([
        ("proyectos", Valor::Lista(proyectos)),
        (
            "cerrados",
            Valor::Lista(cerrados.iter().map(cerrado).collect()),
        ),
    ]))
}

/// `admin.pendientes`. Sin parámetros.
///
/// # Errors
///
/// [`ErrorTuberia::Internal`] si falla la lectura en el almacén.
pub fn pendientes(p: &Peticion) -> Resultado {
    lista(&p.estado.base, ahora_ms()).map_err(|e| ErrorTuberia::Internal(e.mensaje_cliente()))
}
