//! `propose_reflection` (`handleProposeReflection` de Node): clusters densos de memorias para que
//! el agente proponga un meta-patrón. NO escribe nada; vive en esta familia porque es la mitad de
//! lectura del ciclo de vida (la otra mitad la firma una persona con `supersede`).
//!
//! Opciones con `??` de Node: ausente o `null` es el valor por defecto. Los tamaños son enteros no
//! negativos y `since` un número; otro tipo es la divergencia DH-1 (en Node se colaban en las
//! comparaciones o en el `k` de la búsqueda con resultados imprevisibles).
//!
//! Puerta pública: [`propose_reflection`].

use super::super::argumentos::debe_ser_numero;
use super::super::contexto::{Base, Contexto};
use super::super::respuesta::Respuesta;
use crate::almacen::ciclo::{reflexionar, OpcionesReflexion};
use crate::compat_js::{es_entero_js, iso_desde_numero_js};
use crate::json::{Objeto, Valor};

/// Un número opcional (`?? defecto`), o el error de DH-1.
fn numero(args: &Valor, campo: &str) -> Result<Option<f64>, String> {
    match args.campo(campo) {
        None | Some(Valor::Nulo) => Ok(None),
        Some(Valor::Numero(x)) => Ok(Some(*x)),
        Some(_) => Err(debe_ser_numero(campo)),
    }
}

/// Un tamaño opcional: entero no negativo.
fn tamano(args: &Valor, campo: &str, defecto: usize) -> Result<usize, String> {
    match numero(args, campo)? {
        None => Ok(defecto),
        Some(x) if es_entero_js(x) && x >= 0.0 && x <= usize::MAX as f64 => Ok(x as usize),
        Some(_) => Err(format!(
            "el parámetro `{campo}` debe ser un entero no negativo."
        )),
    }
}

/// `propose_reflection`. Nunca lanza.
pub fn propose_reflection<B: Base>(cx: &mut Contexto<'_, B>, args: &Valor) -> Respuesta {
    match reflexion(cx, args) {
        Ok(r) => r,
        Err(e) => Respuesta::Error(format!("propose_reflection: {e}")),
    }
}

fn reflexion<B: Base>(cx: &Contexto<'_, B>, args: &Valor) -> Result<Respuesta, String> {
    let defecto = OpcionesReflexion::default();
    let opciones = OpcionesReflexion {
        desde: numero(args, "since")?,
        tamano_minimo: tamano(args, "min_cluster_size", defecto.tamano_minimo)?,
        umbral: numero(args, "similarity_threshold")?.unwrap_or(cx.entorno.umbral_reflexion),
        vecinos_por_nodo: tamano(args, "neighbors_per_node", defecto.vecinos_por_nodo)?,
        max_clusters: tamano(args, "max_clusters", defecto.max_clusters)?,
    };
    // `since ? new Date(since).toISOString() : null`: 0 es falso; fuera del rango de fechas de
    // JavaScript `toISOString` lanza `RangeError: Invalid time value`.
    let iso = match opciones.desde {
        Some(x) if x != 0.0 => Some(iso_desde_numero_js(x).ok_or("Invalid time value")?),
        _ => None,
    };
    let r = cx
        .base
        .con(|a| a.leer(|l| reflexionar(l, &opciones)))
        .map_err(|e| e.mensaje_cliente())?;
    let j = r.a_json();
    let mut stats = j
        .campo("stats")
        .and_then(Valor::como_objeto)
        .cloned()
        .unwrap_or_else(Objeto::new);
    stats.insertar("since_iso", iso.map_or(Valor::Nulo, Valor::Texto));
    let mut o = Objeto::new();
    o.insertar("stats", Valor::Objeto(stats));
    o.insertar(
        "clusters",
        j.campo("clusters")
            .cloned()
            .unwrap_or(Valor::Lista(Vec::new())),
    );
    Ok(Respuesta::Json(Valor::Objeto(o)))
}
