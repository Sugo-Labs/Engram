//! Lo que el recall de la herramienta y el de los hooks del demonio comparten: UNA llamada al motor
//! con el vector ya calculado y la mecánica del juez continuo (los dos brazos de un experimento
//! intercalados por team-draft).
//!
//! Por qué aquí y no en cada consumidor: el canario del hook de turno y el recall manual miden lo
//! mismo con el mismo experimento activo; si cada uno armara los brazos o intercalara por su
//! cuenta, el juez compararía listas fabricadas con reglas distintas (dos tuberías de recall).
//!
//! Puerta pública (del crate): [`recuperar_con_vector`], [`brazo`], [`entrelazar_brazos`],
//! [`Entrelazado`].

use crate::herramientas::Base;
use crate::json::{Objeto, Valor};
use crate::recall::intercalado::Equipo;
use crate::recall::respuesta::{FilaRecall, RespuestaRecall};
use crate::recall::{
    intercalar_team_draft, recuperar, semilla_de, EntornoRecall, OpcionesRecall, VectorFijo,
};

/// Una llamada al motor con el vector ya calculado, dentro de un tramo corto del almacén.
///
/// El embebido va SIEMPRE fuera: quien llama calcula `vector` antes y esta función solo toma el
/// cerrojo para rankear. Lo que el motor degradó viaja en `avisos` de la respuesta.
///
/// # Errors
/// El mensaje para el cliente de un fallo del almacén o de una opción inválida.
pub(crate) fn recuperar_con_vector<B: Base>(
    base: &B,
    vector: &[f32],
    consulta: &str,
    opciones: &OpcionesRecall,
    motor: &EntornoRecall,
    ahora: i64,
) -> Result<RespuestaRecall, String> {
    base.con(|a| {
        Ok(recuperar(
            a,
            &VectorFijo(vector),
            consulta,
            opciones,
            motor,
            ahora,
        ))
    })
    .map_err(|e| e.mensaje_cliente())?
    .map_err(|e| match e {
        crate::error::ErrorRecall::Almacen(a) => a.mensaje_cliente(),
        otro => otro.to_string(),
    })
}

/// Las opciones de un brazo del experimento: `{...base, ...arm}` de Node. Un brazo que no es
/// objeto (o `null`) no aporta claves.
pub(crate) fn brazo(base: &Objeto, exp: &Valor, clave: &str) -> OpcionesRecall {
    let mut o = base.clone();
    if let Some(b) = exp.campo(clave).and_then(Valor::como_objeto) {
        for (k, v) in b.iter() {
            o.insertar(k, v.clone());
        }
    }
    OpcionesRecall::desde_js(&o)
}

/// Resultado de intercalar los dos brazos.
pub(crate) struct Entrelazado {
    /// Primarios intercalados y, detrás, las expansiones del brazo A (el statu quo).
    pub filas: Vec<FilaRecall>,
    /// `{exp_id, exp_name, teams}` para el canario.
    pub meta: Objeto,
}

/// Intercala los PRIMARIOS de los dos brazos con la semilla de la consulta; las expansiones solo
/// se conservan del brazo A.
pub(crate) fn entrelazar_brazos(
    a: Vec<FilaRecall>,
    b: Vec<FilaRecall>,
    consulta: &str,
    exp: &Valor,
) -> Entrelazado {
    let prim_b: Vec<FilaRecall> = b.into_iter().filter(FilaRecall::es_primaria).collect();
    let (prim_a, expansiones): (Vec<FilaRecall>, Vec<FilaRecall>) =
        a.into_iter().partition(FilaRecall::es_primaria);
    let k = prim_a.len().max(prim_b.len());
    let entrelazado = intercalar_team_draft(&prim_a, &prim_b, k, semilla_de(consulta));
    let mut equipos = Objeto::new();
    for (id, equipo) in &entrelazado.equipos {
        let nombre = match equipo {
            Equipo::A => "A",
            Equipo::B => "B",
        };
        equipos.insertar(id.as_str(), Valor::Texto(nombre.to_string()));
    }
    let mut meta = Objeto::new();
    meta.insertar("exp_id", exp.campo("id").cloned().unwrap_or(Valor::Nulo));
    meta.insertar(
        "exp_name",
        exp.campo("name").cloned().unwrap_or(Valor::Nulo),
    );
    meta.insertar("teams", Valor::Objeto(equipos));
    Entrelazado {
        filas: entrelazado
            .elementos
            .into_iter()
            .chain(expansiones)
            .collect(),
        meta,
    }
}
