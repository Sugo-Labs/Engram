//! Juez continuo A/B por interleaving (`Experiments.js`): creación de experimentos, lectura del
//! activo con sus brazos y sellado del veredicto. Los brazos son overrides JSON sobre la
//! configuración del recall. Solo hay UN experimento `running` a la vez.
//!
//! Incluye las cuatro sentencias sobre `experiments` que Node tiene fuera de la clase: el aviso
//! de arranque de veredictos recientes (`notices.js:104`) y las lecturas y el aborto de
//! `bin/pulse.js`. Son el mismo dominio y así la tabla tiene un solo dueño.
//!
//! Los números de JavaScript se ligan como `REAL` (§3.8). Las columnas numéricas se leen como
//! `f64` (`Fila::numero`), porque una columna `INTEGER` que recibió un `REAL` no entero
//! (`nMin = 2.5`) lo conserva.
//!
//! Puerta pública: [`crear`], [`activo`], [`sellar_resultado`], [`veredictos_recientes`],
//! [`todos`], [`por_id`], [`abortar`] y los tipos de entrada y salida.

use super::modelo::definir_fila;
use super::sqlite::NumeroJs;
use super::transaccion::{Lectura, Transaccion};
use crate::error::ErrorAlmacen;
use crate::json::{escribir, leer, numero_a_texto, objeto, Valor as Json};

/// Columnas de `experiments`, en el orden de [`Experimento`]. Lectura explícita por nombre: el
/// orden de columnas de una base depende de su historia (`kind` se añadió con un `ALTER`).
macro_rules! columnas_experimento {
    () => {
        "id, name, kind, arm_a, arm_b, status, wins_a, wins_b, p_b, p_min, n_min, n_max, created_at, decided_at"
    };
}

/// `Experiments.create`: ¿hay uno `running`? (`Experiments.js:41`).
const EN_MARCHA: &str = "SELECT id, name FROM experiments WHERE status = 'running'";
/// `Experiments.create`, el alta (`Experiments.js:43`).
const INSERTAR: &str = "INSERT INTO experiments (name, kind, arm_a, arm_b, p_min, n_min, n_max, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)";
/// `Experiments.getActive` (`Experiments.js:56`).
const ACTIVO: &str = concat!(
    "SELECT ",
    columnas_experimento!(),
    " FROM experiments WHERE status = 'running' LIMIT 1"
);
/// `Experiments.updateResult`, lectura previa (`Experiments.js:84`).
const ESTADO_PREVIO: &str = "SELECT id, kind, status FROM experiments WHERE id = ?1";
/// `Experiments.updateResult`, el sellado (`Experiments.js:96`).
const SELLAR: &str =
    "UPDATE experiments SET wins_a = ?1, wins_b = ?2, p_b = ?3, status = ?4, decided_at = ?5 WHERE id = ?6";
/// Aviso de arranque (`notices.js:104`): veredictos sellados desde `?1`.
const VEREDICTOS: &str = "SELECT name, kind, status, wins_a, wins_b FROM experiments WHERE decided_at IS NOT NULL AND decided_at >= ?1";
/// `bin/pulse.js:167` y `:205`: todos, por id.
const TODOS: &str = concat!(
    "SELECT ",
    columnas_experimento!(),
    " FROM experiments ORDER BY id"
);
/// `bin/pulse.js:143`, con la lista de columnas completa en vez de solo `n_min`.
const POR_ID: &str = concat!(
    "SELECT ",
    columnas_experimento!(),
    " FROM experiments WHERE id = ?1"
);
/// `bin/pulse.js:193`: aborta el experimento `running` de ese nombre.
const ABORTAR: &str =
    "UPDATE experiments SET status = 'aborted', decided_at = ?1 WHERE name = ?2 AND status = 'running'";

definir_fila! {
    /// Una fila completa de `experiments` (los brazos, todavía como texto JSON).
    Experimento {
        id: i64 = "id",
        name: String = "name",
        kind: String = "kind",
        arm_a: String = "arm_a",
        arm_b: String = "arm_b",
        status: String = "status",
        wins_a: f64 = "wins_a",
        wins_b: f64 = "wins_b",
        p_b: Option<f64> = "p_b",
        p_min: f64 = "p_min",
        n_min: f64 = "n_min",
        n_max: f64 = "n_max",
        created_at: i64 = "created_at",
        decided_at: Option<i64> = "decided_at",
    }
}

impl Experimento {
    /// La forma de `getActive`: la fila más los brazos ya parseados (`armA` y `armB`). `None` si
    /// alguno no es JSON válido: mejor sin experimento que romper el recall.
    pub fn con_brazos(&self) -> Option<Json> {
        let (Json::Objeto(mut fila), Ok(a), Ok(b)) =
            (self.a_json(), leer(&self.arm_a), leer(&self.arm_b))
        else {
            return None;
        };
        fila.insertar("armA", a);
        fila.insertar("armB", b);
        Some(Json::Objeto(fila))
    }
}

/// Datos de un experimento nuevo (`create`). Los brazos son JSON libre.
#[derive(Debug, Clone, Default)]
pub struct NuevoExperimento<'a> {
    /// Nombre único del experimento.
    pub name: &'a str,
    /// Configuración del brazo A (JSON libre).
    pub arm_a: Option<&'a Json>,
    /// Configuración del brazo B (JSON libre).
    pub arm_b: Option<&'a Json>,
    /// `aa` o `ab`; sin valor se deduce del nombre.
    pub kind: Option<&'a str>,
    /// Sin valor, 0,95.
    pub p_min: Option<f64>,
    /// Sin valor, 100.
    pub n_min: Option<f64>,
    /// Sin valor, 1000.
    pub n_max: Option<f64>,
}

/// Lo que devolvía `create`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExperimentoCreado {
    /// Identificador asignado.
    pub id: i64,
    /// Nombre guardado.
    pub name: String,
    /// Tipo resuelto: `aa` o `ab`.
    pub kind: &'static str,
}

impl ExperimentoCreado {
    /// La forma JSON de Node.
    pub fn a_json(&self) -> Json {
        objeto([
            ("id", Json::Numero(self.id as f64)),
            ("name", Json::Texto(self.name.clone())),
            ("kind", Json::Texto(self.kind.to_owned())),
        ])
    }
}

/// ¿Empieza por `aa-` sin distinguir mayúsculas? (`/^aa-/i`).
fn es_nombre_de_aa(nombre: &str) -> bool {
    nombre
        .as_bytes()
        .get(..3)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"aa-"))
}

/// Un brazo como el texto de `JSON.stringify`, o el mensaje de Node si falta.
fn brazo(v: Option<&Json>) -> Result<&Json, ErrorAlmacen> {
    match v {
        Some(Json::Nulo) | None => Err(ErrorAlmacen::regla(
            "createExperiment: armA y armB obligatorios",
        )),
        Some(j) => Ok(j),
    }
}

/// Crea un experimento; falla si ya hay uno `running` (van de uno en uno).
///
/// El `kind` explícito MANDA; si se omite, se deduce del CONVENIO DE NOMBRE (`aa-*` = test A/A de
/// validación del juez). Porqué: el tipo gobierna la regla de sellado, y un A/A creado como `ab`
/// por olvido queda atado al presupuesto de un A/B (`n_max`) y no sella nunca: el defecto que
/// dejó el bucle autoevaluable bloqueado. La deducción cierra el agujero en la API; la migración
/// de datos lo cerró en las bases ya creadas.
///
/// # Errors
/// [`ErrorAlmacen::Regla`] con el mensaje de Node si falta el nombre o un brazo, el tipo no es
/// válido o ya hay uno `running`; también si `p_min`, `n_min` o `n_max` están fuera de rango
/// (ver `validar_rangos`); los fallos de SQLite al escribir.
pub fn crear(
    t: &mut Transaccion<'_>,
    e: &NuevoExperimento<'_>,
) -> Result<ExperimentoCreado, ErrorAlmacen> {
    if e.name.is_empty() {
        return Err(ErrorAlmacen::regla("createExperiment: name obligatorio"));
    }
    let (arm_a, arm_b) = (brazo(e.arm_a), brazo(e.arm_b));
    let (arm_a, arm_b) = (arm_a?, arm_b?);
    let tipo = match e.kind {
        Some("aa") => "aa",
        Some("ab") => "ab",
        Some(otro) => {
            return Err(ErrorAlmacen::regla(format!(
                "createExperiment: kind inválido «{otro}» (usa 'aa' o 'ab')"
            )))
        }
        None if es_nombre_de_aa(e.name) => "aa",
        None => "ab",
    };
    let (p_min, n_min, n_max) = (
        e.p_min.unwrap_or(0.95),
        e.n_min.unwrap_or(100.0),
        e.n_max.unwrap_or(1000.0),
    );
    validar_rangos(p_min, n_min, n_max)?;
    let c = t.conexion();
    if let Some((id, nombre)) = c
        .preparar(EN_MARCHA)?
        .una(&[], |f| Ok((f.entero(0)?, f.texto(1)?.to_owned())))?
    {
        return Err(ErrorAlmacen::regla(format!(
            "createExperiment: ya hay un experimento running (#{id} {nombre}); decídelo o abórtalo antes"
        )));
    }
    let texto = |j: &Json| {
        escribir(j).map_err(|er| ErrorAlmacen::regla(format!("brazo no serializable: {er}")))
    };
    c.preparar(INSERTAR)?.ejecutar(&[
        &e.name,
        &tipo,
        &texto(arm_a)?,
        &texto(arm_b)?,
        &NumeroJs(p_min),
        &NumeroJs(n_min),
        &NumeroJs(n_max),
        &NumeroJs::from(t.lectura().ahora()),
    ])?;
    Ok(ExperimentoCreado {
        id: c.ultimo_id(),
        name: e.name.to_owned(),
        kind: tipo,
    })
}

/// Rangos de la regla de decisión de un experimento nuevo.
///
/// CAUSA RAÍZ (auditoría 09/12, M4-08): el alta guardaba lo que llegase; un `p_min` fuera de
/// `[0, 1]`, un `n_max` menor que `n_min` o un número no finito (que SQLite guarda como NULL)
/// dejaban un experimento que el juez no puede decidir nunca, o que decide a la primera, y el
/// fallo solo se veía días después en el pulso. Se rechaza en el alta con un error de dominio.
fn validar_rangos(p_min: f64, n_min: f64, n_max: f64) -> Result<(), ErrorAlmacen> {
    let numero = numero_a_texto;
    if !(0.0..=1.0).contains(&p_min) {
        return Err(ErrorAlmacen::regla(format!(
            "createExperiment: pMin={} fuera de rango (debe estar entre 0 y 1)",
            numero(p_min)
        )));
    }
    if !n_min.is_finite() || n_min < 0.0 {
        return Err(ErrorAlmacen::regla(format!(
            "createExperiment: nMin={} inválido (debe ser un número finito >= 0)",
            numero(n_min)
        )));
    }
    if !n_max.is_finite() || n_max < n_min {
        return Err(ErrorAlmacen::regla(format!(
            "createExperiment: nMax={} inválido (debe ser un número finito >= nMin)",
            numero(n_max)
        )));
    }
    Ok(())
}

/// El experimento `running` con los brazos parseados, o `None` (`getActive`).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn activo(l: &Lectura<'_>) -> Result<Option<Json>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(ACTIVO)?
        .una(&[], Experimento::de_fila)?
        .and_then(|e| e.con_brazos()))
}

/// Lo que devolvía `updateResult`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultadoSellado {
    /// `true` si el resultado ya decide el experimento.
    pub decided: bool,
    /// Estado en que queda el experimento.
    pub status: &'static str,
}

impl ResultadoSellado {
    /// La forma JSON de Node.
    pub fn a_json(&self) -> Json {
        objeto([
            ("decided", Json::Booleano(self.decided)),
            ("status", Json::Texto(self.status.to_owned())),
        ])
    }
}

/// Estado que se guarda para un veredicto de la regla de decisión sobre un experimento de ese
/// tipo. Traduce VEREDICTO (lo que dice la regla) a ESTADO (lo que se guarda y se muestra). En un
/// A/A «promover» significa juez roto y «no separar» es el éxito:
/// - `aa_fail` y `promote_*` sobre un A/A dan `judge_broken`. Por qué ese nombre y no uno nuevo
///   `aa_fail`: `judge_broken` ya existe en el `CHECK` del esquema y ya lo pintan en rojo el aviso
///   de arranque y el pulse; dos estados con el mismo significado obligarían a tocar ambos
///   renders y a reconstruir la tabla por un `CHECK` (DRY).
/// - `aa_ok` y `no_separa` sobre un A/A dan `aa_ok` (juez validado, puerta abierta).
///
/// Se aceptan también los veredictos VIEJOS (`promote_*` y `no_separa`) sobre un A/A: la regla los
/// emitía así antes de 2026-09 y hay llamadores que los pasan a mano. Un veredicto desconocido, o
/// uno de A/A sobre un A/B, deja el experimento `running`: ante un cruce inesperado, no sellar es
/// la opción segura.
fn estado_para(tipo: &str, veredicto: &str) -> &'static str {
    if tipo == "aa" {
        match veredicto {
            "aa_fail" | "promote_a" | "promote_b" => "judge_broken",
            "aa_ok" | "no_separa" => "aa_ok",
            _ => "running",
        }
    } else {
        match veredicto {
            "promote_a" => "promote_a",
            "promote_b" => "promote_b",
            "no_separa" => "no_separa",
            _ => "running",
        }
    }
}

/// Resultado que persiste [`sellar_resultado`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Resultado<'a> {
    /// Victorias del brazo A.
    pub wins_a: f64,
    /// Victorias del brazo B.
    pub wins_b: f64,
    /// Probabilidad de que B sea mejor.
    pub p_b: f64,
    /// Texto del veredicto tal como se guarda.
    pub veredicto: &'a str,
}

/// Persiste las victorias y, si la regla decidió, sella el veredicto (`updateResult`).
///
/// # Errors
/// [`ErrorAlmacen::Regla`] si el experimento no existe o ya no está `running`; los fallos de
/// SQLite al leer o escribir.
pub fn sellar_resultado(
    t: &mut Transaccion<'_>,
    id: i64,
    r: &Resultado<'_>,
) -> Result<ResultadoSellado, ErrorAlmacen> {
    let c = t.conexion();
    let (tipo, estado_previo) = c
        .preparar(ESTADO_PREVIO)?
        .una(&[&NumeroJs::from(id)], |f| {
            Ok((f.texto(1)?.to_owned(), f.texto(2)?.to_owned()))
        })?
        .ok_or_else(|| {
            ErrorAlmacen::regla(format!(
                "updateExperimentResult: experimento #{} no existe",
                numero_a_texto(id as f64)
            ))
        })?;
    // CAUSA RAÍZ (auditoría 09/12, M4-08; decisión 14): el `status` se leía y no se usaba, y un
    // experimento ya decidido (o abortado) se podía volver a sellar con otro veredicto y otra
    // fecha, borrando el que ya se había anunciado. Solo se sella el que sigue `running`.
    if estado_previo != "running" {
        return Err(ErrorAlmacen::regla(format!(
            "updateExperimentResult: experimento #{} ya no está en marcha (status {estado_previo}); no se vuelve a sellar",
            numero_a_texto(id as f64)
        )));
    }
    let estado = estado_para(&tipo, r.veredicto);
    let decidido = estado != "running";
    let ahora = t.lectura().ahora();
    c.preparar(SELLAR)?.ejecutar(&[
        &NumeroJs(r.wins_a),
        &NumeroJs(r.wins_b),
        &NumeroJs(r.p_b),
        &estado,
        &decidido.then_some(NumeroJs::from(ahora)),
        &NumeroJs::from(id),
    ])?;
    Ok(ResultadoSellado {
        decided: decidido,
        status: estado,
    })
}

/// Un veredicto reciente para el aviso de arranque.
#[derive(Debug, Clone, PartialEq)]
pub struct Veredicto {
    /// Nombre del experimento.
    pub name: String,
    /// Tipo: `aa` o `ab`.
    pub kind: String,
    /// Estado del experimento.
    pub status: String,
    /// Victorias del brazo A.
    pub wins_a: f64,
    /// Victorias del brazo B.
    pub wins_b: f64,
}

/// Veredictos sellados desde `desde_ms` (`notices.js`: las últimas 24 h).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn veredictos_recientes(
    l: &Lectura<'_>,
    desde_ms: i64,
) -> Result<Vec<Veredicto>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(VEREDICTOS)?
        .filas(&[&NumeroJs::from(desde_ms)], |f| {
            Ok(Veredicto {
                name: f.texto(0)?.to_owned(),
                kind: f.texto(1)?.to_owned(),
                status: f.texto(2)?.to_owned(),
                wins_a: f.numero(3)?,
                wins_b: f.numero(4)?,
            })
        })?)
}

/// Todos los experimentos por id (`pulse`).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn todos(l: &Lectura<'_>) -> Result<Vec<Experimento>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(TODOS)?
        .filas(&[], Experimento::de_fila)?)
}

/// Un experimento por id (`pulse`), o `None`.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub fn por_id(l: &Lectura<'_>, id: i64) -> Result<Option<Experimento>, ErrorAlmacen> {
    Ok(l.conexion()
        .preparar(POR_ID)?
        .una(&[&NumeroJs::from(id)], Experimento::de_fila)?)
}

/// Aborta el experimento `running` de ese nombre (`pulse --abort`). Devuelve si había uno.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub fn abortar(t: &mut Transaccion<'_>, nombre: &str) -> Result<bool, ErrorAlmacen> {
    let ahora = t.lectura().ahora();
    Ok(t.conexion()
        .preparar(ABORTAR)?
        .ejecutar(&[&NumeroJs::from(ahora), &nombre])?
        > 0)
}
