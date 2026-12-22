//! Lo que se sabe de un pendiente VIVO además de su fila (tabla `pendientes_estado`): de qué carpeta
//! salió, a quién espera, con qué condición o después de cuál toca, cuándo se revisó, cuántas veces
//! se ha dicho y hasta cuándo está pospuesto. Dueño único de esa tabla; la fila de `memories` es de
//! [`super`] y el histórico, de [`super::cierre`].
//!
//! Un pendiente sin fila aquí tiene los valores por defecto: por eso el alta solo escribe si hay algo
//! que decir y toda escritura es un «inserta o actualiza». Se borra por la cascada del esquema. La
//! lectura va en el `LEFT JOIN` de [`super::listar_pendientes`].
//!
//! Escribir aquí no toca `memories.updated_at`: revisar o posponer no es cambiar el encargo.
//!
//! La condición forma parte de lo que se busca por parecido: el texto que se embebe de un pendiente
//! lo decide [`texto_a_embeber`] y TODO el que calcule ese vector (alta, edición, reapertura,
//! `correct`, `repair` y reindexado) se lo pide.
//!
//! Puerta pública: [`Espera`], [`texto_a_embeber`] y, dentro del crate, `DatosDeEstado`,
//! `CambiosDeEstado`, `leer`, `condiciones`, `anotar_alta`, `anotar_revision`, `anotar_dichas`,
//! `anotar_comprobadas` y `posponer`. Quién va después de quién es de [`super::cadena`].

use std::borrow::Cow;
use std::collections::HashMap;

use super::cadena::exigir_anterior;
use crate::almacen::esquema::tiene_vida_de_pendientes;
use crate::almacen::id::IdMemoria;
use crate::almacen::modelo::{definir_fila, CampoFila};
use crate::almacen::sqlite::{Fila, NumeroJs};
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::compat_js::{colapsar_espacios_js, longitud_utf16, recortar_js};
use crate::error::{ErrorAlmacen, ErrorSqlite};
use crate::json::Valor as Json;

/// Tope de la condición, como el del título: las dos son una línea y se embeben juntas.
pub(crate) const CONDICION_MAX: usize = 150;

const GUARDAR: &str = "INSERT INTO pendientes_estado (memory_id, carpeta_origen, espera, condicion, despues_de, revisada_en, revisada_por) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT(memory_id) DO UPDATE SET carpeta_origen = excluded.carpeta_origen, espera = excluded.espera, condicion = excluded.condicion, despues_de = excluded.despues_de, revisada_en = excluded.revisada_en, revisada_por = excluded.revisada_por, veces_dicha = 0";
const POSPONER: &str = "INSERT INTO pendientes_estado (memory_id, revisada_en, pospuesta_hasta, revisada_por) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(memory_id) DO UPDATE SET revisada_en = excluded.revisada_en, revisada_por = excluded.revisada_por, veces_dicha = 0, pospuesta_hasta = excluded.pospuesta_hasta";
/// `?4` es si se le dice al usuario (1) o solo lo comprueba el modelo (0). Decirlo otra vez el mismo día
/// (dos ventanas, un reinicio) no cuenta como otra vez ignorado.
const ANOTAR_DICHA: &str = "INSERT INTO pendientes_estado (memory_id, veces_dicha, dicha_en) SELECT id, ?4, ?2 FROM memories WHERE id = ?1 ON CONFLICT(memory_id) DO UPDATE SET veces_dicha = veces_dicha + ?4 * (dicha_en IS NULL OR excluded.dicha_en - dicha_en >= ?3), dicha_en = excluded.dicha_en";
/// Entre dos veces que cuentan como dicho.
const ENTRE_VECES_MS: i64 = 12 * 60 * 60 * 1000;
const DATOS: &str = "SELECT carpeta_origen, espera, condicion, despues_de FROM pendientes_estado WHERE memory_id = ?1";
const CONDICIONES: &str =
    "SELECT memory_id, condicion FROM pendientes_estado WHERE condicion IS NOT NULL";

/// De quién depende el siguiente paso de un pendiente.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Espera {
    /// Lo puede hacer el asistente.
    #[default]
    Asistente,
    /// Falta una respuesta o un gesto del usuario.
    Usuario,
}

impl Espera {
    /// Valor de la columna `espera`.
    pub fn como_texto(self) -> &'static str {
        match self {
            Espera::Asistente => "asistente",
            Espera::Usuario => "usuario",
        }
    }
}

impl CampoFila for Espera {
    /// El esquema solo admite los dos valores (`CHECK`).
    fn leer(f: &Fila<'_>, i: usize) -> Result<Self, ErrorSqlite> {
        Ok(match f.texto(i)? {
            "usuario" => Espera::Usuario,
            _ => Espera::Asistente,
        })
    }
    fn a_json(&self) -> Json {
        Json::Texto(self.como_texto().to_owned())
    }
}

/// El texto cuyo vector es la pista de un pendiente: su título y, si la tiene, su condición. Sin
/// condición es el título tal cual, igual que el de cualquier memoria.
pub fn texto_a_embeber<'a>(titulo: &'a str, condicion: Option<&str>) -> Cow<'a, str> {
    match condicion {
        Some(c) => Cow::Owned(format!("{titulo}. Cuando: {c}")),
        None => Cow::Borrowed(titulo),
    }
}

definir_fila! {
    solo_lectura
    /// Lo que un pendiente conserva de su estado mientras vive, se cierra y se reabre.
    #[derive(Default)]
    DatosDeEstado {
        carpeta_origen: Option<String> = "carpeta_origen",
        espera: Espera = "espera",
        condicion: Option<String> = "condicion",
        despues_de: Option<IdMemoria> = "despues_de",
    }
}

/// Cambios de una revisión: `None` = no tocar; `Some(None)` = quitar.
#[derive(Debug, Clone, Default)]
pub(crate) struct CambiosDeEstado<'a> {
    /// Quién revisa (`claude-code`, `usuario`...), si se sabe.
    pub(crate) quien: Option<&'a str>,
    /// Carpeta de la sesión que revisa: solo se guarda si no se sabía de dónde salió.
    pub(crate) carpeta: Option<&'a str>,
    /// A quién espera ahora.
    pub(crate) espera: Option<Espera>,
    /// Condición en lenguaje natural, ya validada con [`condicion_valida`].
    pub(crate) condicion: Option<Option<&'a str>>,
    /// Pendiente al que va detrás.
    pub(crate) despues_de: Option<Option<IdMemoria>>,
}

/// La condición lista para guardar: en una línea y de 1 a 150 caracteres. `Err` con el motivo.
pub(crate) fn condicion_valida(texto: &str) -> Result<String, String> {
    let limpia = colapsar_espacios_js(recortar_js(texto));
    match longitud_utf16(&limpia) {
        0 => Err("la condición está vacía".to_owned()),
        n if n > CONDICION_MAX => Err(format!(
            "la condición tiene {n} caracteres y el máximo es {CONDICION_MAX}"
        )),
        _ => Ok(limpia),
    }
}

/// Estado guardado de un pendiente (el de por defecto si no tiene fila o la base está sin migrar).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub(crate) fn leer(l: &Lectura<'_>, id: IdMemoria) -> Result<DatosDeEstado, ErrorAlmacen> {
    if !tiene_vida_de_pendientes(l.conexion())? {
        return Ok(DatosDeEstado::default());
    }
    Ok(l.conexion()
        .preparar(DATOS)?
        .una(&[&id], DatosDeEstado::de_fila)?
        .unwrap_or_default())
}

/// Las condiciones de todos los pendientes que la tienen, para quien recalcula vectores en bloque.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la lectura en SQLite.
pub(crate) fn condiciones(l: &Lectura<'_>) -> Result<HashMap<IdMemoria, String>, ErrorAlmacen> {
    if !tiene_vida_de_pendientes(l.conexion())? {
        return Ok(HashMap::new());
    }
    Ok(l.conexion()
        .preparar(CONDICIONES)?
        .filas(&[], |f| {
            Ok((IdMemoria::leer(f, 0)?, f.texto(1)?.to_owned()))
        })?
        .into_iter()
        .collect())
}

fn guardar(
    t: &Transaccion<'_>,
    id: IdMemoria,
    d: &DatosDeEstado,
    revision: Option<(i64, Option<&str>)>,
) -> Result<(), ErrorAlmacen> {
    t.conexion().preparar(GUARDAR)?.ejecutar(&[
        &id,
        &d.carpeta_origen,
        &d.espera.como_texto(),
        &d.condicion,
        &d.despues_de,
        &revision.map(|(cuando, _)| NumeroJs::from(cuando)),
        &revision.and_then(|(_, quien)| quien),
    ])?;
    Ok(())
}

/// Estado de un pendiente recién creado. Sin nada que decir no escribe fila.
pub(super) fn anotar_alta(
    t: &Transaccion<'_>,
    id: IdMemoria,
    datos: &DatosDeEstado,
) -> Result<(), ErrorAlmacen> {
    if *datos == DatosDeEstado::default() {
        return Ok(());
    }
    guardar(t, id, datos, None)
}

/// Estado de un pendiente que vuelve del histórico: el que tenía, revisado ahora por `quien`.
pub(super) fn restaurar(
    t: &Transaccion<'_>,
    id: IdMemoria,
    datos: &DatosDeEstado,
    quien: Option<&str>,
) -> Result<(), ErrorAlmacen> {
    guardar(t, id, datos, Some((t.lectura().ahora(), quien)))
}

/// Anota que alguien ha mirado este pendiente y sigue en pie: aplica los cambios, pone la fecha de
/// revisión y vuelve a cero las veces dicho. Devuelve qué cambió, con el nombre del parámetro de
/// `pending` (`waits_for`, `when`, `after`).
///
/// # Errors
///
/// [`ErrorAlmacen`] de regla si no puede ir después del que se pide ([`exigir_anterior`]); también si
/// `id` no existe o falla SQLite.
pub(crate) fn anotar_revision(
    t: &Transaccion<'_>,
    id: IdMemoria,
    cambios: &CambiosDeEstado<'_>,
) -> Result<Vec<&'static str>, ErrorAlmacen> {
    let l = t.lectura();
    let antes = leer(&l, id)?;
    let ahora = DatosDeEstado {
        carpeta_origen: antes
            .carpeta_origen
            .clone()
            .or_else(|| cambios.carpeta.map(str::to_owned)),
        espera: cambios.espera.unwrap_or(antes.espera),
        condicion: match cambios.condicion {
            Some(c) => c.map(str::to_owned),
            None => antes.condicion.clone(),
        },
        despues_de: cambios.despues_de.unwrap_or(antes.despues_de),
    };
    if let (true, Some(anterior)) = (ahora.despues_de != antes.despues_de, ahora.despues_de) {
        exigir_anterior(&l, Some(id), anterior)?;
    }
    guardar(t, id, &ahora, Some((l.ahora(), cambios.quien)))?;
    let mut cambiados = Vec::new();
    if ahora.espera != antes.espera {
        cambiados.push("waits_for");
    }
    if ahora.condicion != antes.condicion {
        cambiados.push("when");
    }
    if ahora.despues_de != antes.despues_de {
        cambiados.push("after");
    }
    Ok(cambiados)
}

/// `quien` pospone un pendiente hasta `hasta` (ms epoch): decidirlo cuenta como revisarlo. El plazo lo valida
/// quien recibe el dato.
///
/// # Errors
///
/// [`ErrorAlmacen`] si `id` no existe o falla la escritura en SQLite.
pub(crate) fn posponer(
    t: &Transaccion<'_>,
    id: IdMemoria,
    hasta: i64,
    quien: Option<&str>,
) -> Result<(), ErrorAlmacen> {
    t.conexion().preparar(POSPONER)?.ejecutar(&[
        &id,
        &NumeroJs::from(t.lectura().ahora()),
        &NumeroJs::from(hasta),
        &quien,
    ])?;
    Ok(())
}

/// Se le han dicho al usuario ahora: la fecha se pone siempre (con ella rotan) y la cuenta solo sube
/// si hacía [`ENTRE_VECES_MS`] que no se decían. Uno que se acaba de cerrar no cuenta ni estorba.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub(crate) fn anotar_dichas(t: &Transaccion<'_>, ids: &[IdMemoria]) -> Result<(), ErrorAlmacen> {
    anotar_entrega(t, ids, 1)
}

/// Se le han dado al modelo para que compruebe su condición: la fecha se pone, para que roten, pero la
/// cuenta no sube. El usuario no los ha oído y no se le puede preguntar por qué los ignora.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla la escritura en SQLite.
pub(crate) fn anotar_comprobadas(
    t: &Transaccion<'_>,
    ids: &[IdMemoria],
) -> Result<(), ErrorAlmacen> {
    anotar_entrega(t, ids, 0)
}

fn anotar_entrega(t: &Transaccion<'_>, ids: &[IdMemoria], cuenta: u8) -> Result<(), ErrorAlmacen> {
    let ahora = NumeroJs::from(t.lectura().ahora());
    let entre_veces = NumeroJs::from(ENTRE_VECES_MS);
    let cuenta = NumeroJs(f64::from(cuenta));
    for id in ids {
        t.conexion()
            .preparar(ANOTAR_DICHA)?
            .ejecutar(&[id, &ahora, &entre_veces, &cuenta])?;
    }
    Ok(())
}
