//! Operaciones del arnés sobre el ciclo de vida (`Lifecycle.js`) y las dos de preparación y
//! atomicidad que el generador de Node añade: traducen los argumentos del guion a
//! `almacen::ciclo` y devuelven el JSON exacto de la operación homónima de `operaciones_node.mjs`.
//!
//! Umbrales de reflexión y de contradicciones: en Node, sin umbral explícito, valen el orgánico del
//! backend activo si `ENGRAM_ORGANIC_THRESHOLDS` está activado y, si no, 0,91 y 0,85. El aislamiento
//! del generador elimina esa variable, así que aquí el valor por defecto es siempre el segundo.

use super::comun::{
    entero, entero_js, id_memoria, numero_o_nan, numero_opcional, opciones, texto_opcional,
};
use super::{vector_de_arg, ErrorOperacion, Registro};
use crate::almacen::ciclo::{
    borrar_arbol, buscar_contradicciones, cabeza_activa, cadena, deshacer_supersesion,
    enlazar_hermanas, ids_de_cascada, predecesoras, reflexionar, superseder,
    OpcionesContradicciones, OpcionesReflexion,
};
use crate::almacen::{Almacen, Espacio, IdMemoria};
use crate::json::{objeto, Valor as Json};

/// Origen por defecto de una supersesión (`origin = 'manual'`, `Lifecycle.js:41`).
const ORIGEN_POR_DEFECTO: &str = "manual";

/// Registra las operaciones del ciclo de vida y las dos de apoyo del diferencial.
pub(super) fn registrar(r: Registro) -> Registro {
    r.con("supersede", op_supersede)
        .con("desupersede", op_desupersede)
        .con("cabeza_activa", op_cabeza_activa)
        .con("cadena", op_cadena)
        .con("predecesoras", op_predecesoras)
        .con("cascada", op_cascada)
        .con("hermanas_enlazar", op_hermanas_enlazar)
        .con("reflexion", op_reflexion)
        .con("contradicciones", op_contradicciones)
        .con("olvidar_arbol", op_olvidar_arbol)
        .con("sabotaje", op_sabotaje)
        .con("vecinos", op_vecinos)
}

fn ids_a_json(ids: &[IdMemoria]) -> Json {
    Json::Lista(ids.iter().map(|i| i.a_json()).collect())
}

fn op_supersede(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let (viejo, nuevo) = (numero_o_nan(args, "old_id"), numero_o_nan(args, "new_id"));
    let motivo = texto_opcional(args, "reason")?;
    let origen = texto_opcional(args, "origin")?.unwrap_or(ORIGEN_POR_DEFECTO);
    let r = a.escribir(|t| superseder(t, viejo, nuevo, motivo, origen))?;
    Ok(r.a_json())
}

fn op_desupersede(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let viejo = numero_o_nan(args, "old_id");
    let r = a.escribir(|t| deshacer_supersesion(t, viejo))?;
    Ok(r.a_json())
}

fn op_cabeza_activa(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "id")?;
    Ok(a.leer(|l| cabeza_activa(l, id))?.a_json())
}

fn op_cadena(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "id")?;
    Ok(a.leer(|l| cadena(l, id))?.a_json())
}

fn op_predecesoras(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "id")?;
    Ok(ids_a_json(&a.leer(|l| predecesoras(l, id))?))
}

fn op_cascada(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "id")?;
    Ok(ids_a_json(&a.leer(|l| ids_de_cascada(l, id))?))
}

/// `linkSiblings(a, b, opciones)`: `options.similarity ?? null` y `options.origin ?? 'remember_related'`.
fn op_hermanas_enlazar(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let (x, y) = (numero_o_nan(args, "a"), numero_o_nan(args, "b"));
    let o = opciones(args);
    let similitud = numero_opcional(o, "similarity")?;
    let origen = texto_opcional(o, "origin")?;
    let r = a.escribir(|t| enlazar_hermanas(t, x, y, similitud, origen))?;
    Ok(r.a_json())
}

/// Entero positivo de una opción de reflexión, o el valor por defecto (`options.x ?? defecto`).
fn tamano(o: &Json, campo: &str, defecto: usize) -> usize {
    entero_js(o, campo)
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(defecto)
}

fn op_reflexion(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let o = opciones(args);
    let por_defecto = OpcionesReflexion::default();
    let opciones = OpcionesReflexion {
        desde: numero_opcional(o, "since")?,
        tamano_minimo: tamano(o, "min_cluster_size", por_defecto.tamano_minimo),
        umbral: numero_opcional(o, "similarity_threshold")?.unwrap_or(por_defecto.umbral),
        vecinos_por_nodo: tamano(o, "neighbors_per_node", por_defecto.vecinos_por_nodo),
        max_clusters: tamano(o, "max_clusters", por_defecto.max_clusters),
    };
    Ok(a.leer(|l| reflexionar(l, &opciones))?.a_json())
}

fn op_contradicciones(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let o = opciones(args);
    let por_defecto = OpcionesContradicciones::default();
    let opciones = OpcionesContradicciones {
        umbral: numero_opcional(o, "similarity_threshold")?.unwrap_or(por_defecto.umbral),
        max_pares: tamano(o, "max_pairs", por_defecto.max_pares),
    };
    Ok(a.leer(|l| buscar_contradicciones(l, &opciones))?.a_json())
}

/// El borrado en cascada del `forget` (`engram-app.js:856-858`): los ids de `getCascadeIds` uno a
/// uno con `deleteMemory` en Node (F-2, varias transacciones) y en un punto de guardado en Rust
/// (DA-4). Devuelve `{deleted_ids}`.
fn op_olvidar_arbol(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let id = id_memoria(args, "id")?;
    let ids = a.escribir(|t| borrar_arbol(t, id))?;
    Ok(objeto([("deleted_ids", ids_a_json(&ids))]))
}

/// Preparación del arnés (no es del almacén): instala o quita un disparador que hace fallar una
/// escritura concreta, para provocar un fallo a mitad de una operación sin necesitar el modelo
/// (DA-4). `baja` falla al borrar una memoria de topic `sabotaje`; `aristas_semanticas`, al
/// insertar cualquier arista semántica; `quitar` desinstala los dos.
fn op_sabotaje(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    const SABOTAJE_BAJA: &str = "CREATE TRIGGER IF NOT EXISTS arnes_sabotaje_baja BEFORE DELETE ON memories WHEN old.topic = 'sabotaje' BEGIN SELECT RAISE(ABORT, 'sabotaje del arnés'); END";
    const SABOTAJE_ARISTAS: &str = "CREATE TRIGGER IF NOT EXISTS arnes_sabotaje_aristas BEFORE INSERT ON memory_semantic_edges BEGIN SELECT RAISE(ABORT, 'sabotaje del arnés'); END";
    const QUITAR_BAJA: &str = "DROP TRIGGER IF EXISTS arnes_sabotaje_baja";
    const QUITAR_ARISTAS: &str = "DROP TRIGGER IF EXISTS arnes_sabotaje_aristas";
    let donde = args.campo("donde").and_then(Json::como_texto).unwrap_or("");
    let sentencias: &[&'static str] = match donde {
        "baja" => &[SABOTAJE_BAJA],
        "aristas_semanticas" => &[SABOTAJE_ARISTAS],
        "quitar" => &[QUITAR_BAJA, QUITAR_ARISTAS],
        otro => {
            return Err(ErrorOperacion::con_mensaje(format!(
                "sabotaje desconocido: «{otro}»"
            )))
        }
    };
    a.escribir(|t| {
        for s in sentencias {
            t.conexion().ejecutar(s)?;
        }
        Ok(())
    })?;
    Ok(Json::Nulo)
}

/// `vecinos`: la búsqueda de vecinos de Node con sqlite-vec frente a la de Rust, para que el
/// arnés vea los empates de DA-1. Devuelve `[[id, bits del f32 de la distancia]]`.
fn op_vecinos(a: &mut Almacen, args: &Json, _reloj: i64) -> Result<Json, ErrorOperacion> {
    let espacio = match args.campo("espacio").and_then(Json::como_texto) {
        Some("trigger") => Espacio::Trigger,
        Some("lesson") => Espacio::Lesson,
        otro => {
            return Err(ErrorOperacion::con_mensaje(format!(
                "espacio desconocido: {otro:?}"
            )))
        }
    };
    let vector = vector_de_arg(
        args.campo("vector")
            .ok_or_else(|| ErrorOperacion::con_mensaje("falta el argumento «vector»"))?,
    )?;
    let k = entero(args, "k")?;
    let k = usize::try_from(k).map_err(|_| ErrorOperacion::con_mensaje("k negativo"))?;
    let vecinos = a.leer(|l| l.vecinos(espacio, &vector, k, None))?;
    Ok(Json::Lista(
        vecinos
            .iter()
            .map(|v| {
                Json::Lista(vec![
                    v.id.a_json(),
                    Json::Numero(f64::from(v.distancia.to_bits())),
                ])
            })
            .collect(),
    ))
}
