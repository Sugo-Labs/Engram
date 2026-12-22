//! Marcas de hook: almacén clave-valor por contexto (sesión + agente) de lo que los hooks necesitan
//! recordar entre llamadas (qué capas ha cargado cada contexto, en qué turno se propuso un plan).
//!
//! Es el dueño del SQL de `marcas_de_hook` y NO sabe qué marcas existen ni qué significan (eso es
//! de las guardas de escritura): solo guarda y devuelve texto. Contexto = (`sesion`, `agente`):
//! un peón comparte `session_id` con la sesión principal (confirmado con entradas reales de Claude
//! Code), así que la clave necesita también el agente, y [`Agente`] es el único sitio que conoce la
//! palabra con la que el principal se guarda en la columna.
//!
//! Todo lo que llega de un hook es entrada no fiable (regla B.9): cada campo se valida y se acota
//! antes de tocar la base. Las escrituras reciben la [`Transaccion`] de quien las llama y las
//! lecturas, [`Lectura`], igual que el resto de dueños del almacén.
//!
//! Puerta pública: [`Agente`], [`IdDePeon`], [`ContextoDeMarcas`], [`poner`], [`leer`],
//! [`listar`], [`listar_con_prefijo`], [`quitar`], [`borrar_sesion`],
//! [`borrar_agente`], [`podar_anteriores_a`], [`Marca`] y los topes.

use super::esquema::tiene_esquema_de_capas;
use super::modelo::CampoFila;
use super::transaccion::{Lectura, Transaccion};
use crate::error::{ErrorAlmacen, MotivoMarcas};

/// Máximo de caracteres de `sesion` y del identificador de un peón.
pub const IDENTIFICADOR_MAX: usize = 128;
/// Máximo de caracteres del nombre de una marca.
pub const MARCA_MAX: usize = 64;
/// Máximo de caracteres del valor de una marca (puede ir vacío).
pub const VALOR_MAX: usize = 512;

/// Cómo se guarda en la columna `agente` el agente principal. Único sitio donde aparece la
/// palabra: [`IdDePeon`] la rechaza para que ningún peón pueda confundirse con el principal.
const PRINCIPAL: &str = "principal";

const PONER: &str = "INSERT INTO marcas_de_hook (sesion, agente, marca, valor, creada_en) VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT(sesion, agente, marca) DO UPDATE SET valor = excluded.valor, creada_en = excluded.creada_en";
const LEER: &str =
    "SELECT valor FROM marcas_de_hook WHERE sesion = ?1 AND agente = ?2 AND marca = ?3";
const LISTAR: &str =
    "SELECT marca, valor FROM marcas_de_hook WHERE sesion = ?1 AND agente = ?2 ORDER BY marca";
/// Por prefijo con `substr` y no con `LIKE`: el `_` de un nombre de marca sería un comodín.
const LISTAR_CON_PREFIJO: &str = "SELECT marca, valor, creada_en FROM marcas_de_hook WHERE sesion = ?1 AND agente = ?2 AND substr(marca, 1, length(?3)) = ?3 ORDER BY creada_en, marca";
const QUITAR: &str = "DELETE FROM marcas_de_hook WHERE sesion = ?1 AND agente = ?2 AND marca = ?3";
const BORRAR_SESION: &str =
    "DELETE FROM marcas_de_hook WHERE sesion = ?1 AND substr(marca, 1, length(?2)) <> ?2";
const BORRAR_AGENTE: &str = "DELETE FROM marcas_de_hook WHERE sesion = ?1 AND agente = ?2";
const PODAR: &str = "DELETE FROM marcas_de_hook WHERE creada_en < ?1";

/// Valida que `texto` tenga entre `minimo` y `maximo` caracteres.
fn acotar(
    campo: &'static str,
    texto: &str,
    minimo: usize,
    maximo: usize,
) -> Result<(), ErrorAlmacen> {
    let longitud = texto.chars().count();
    if longitud < minimo || longitud > maximo {
        return Err(ErrorAlmacen::Marcas {
            motivo: MotivoMarcas::CampoFueraDeRango {
                campo,
                minimo,
                maximo,
                longitud,
            },
        });
    }
    Ok(())
}

/// Identificador de un peón (`agent_id` del hook): 1 a 128 caracteres y distinto de la palabra
/// reservada del principal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdDePeon(String);

impl IdDePeon {
    /// Valida `texto`.
    ///
    /// # Errors
    ///
    /// [`MotivoMarcas::CampoFueraDeRango`] si no mide entre 1 y 128 caracteres;
    /// [`MotivoMarcas::AgenteReservado`] si es la palabra del principal.
    pub fn nuevo(texto: &str) -> Result<IdDePeon, ErrorAlmacen> {
        acotar("agente", texto, 1, IDENTIFICADOR_MAX)?;
        if texto == PRINCIPAL {
            return Err(ErrorAlmacen::Marcas {
                motivo: MotivoMarcas::AgenteReservado,
            });
        }
        Ok(IdDePeon(texto.to_owned()))
    }
}

/// Quién escribe o lee las marcas dentro de una sesión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Agente {
    /// La sesión principal.
    Principal,
    /// Un peón, por su identificador.
    Peon(IdDePeon),
}

impl Agente {
    /// Valor de la columna `agente`.
    fn como_texto(&self) -> &str {
        match self {
            Agente::Principal => PRINCIPAL,
            Agente::Peon(id) => &id.0,
        }
    }
}

/// Contexto de unas marcas: sesión (`session_id` del hook, 1 a 128 caracteres) y agente.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextoDeMarcas {
    sesion: String,
    agente: Agente,
}

impl ContextoDeMarcas {
    /// Valida la sesión.
    ///
    /// # Errors
    ///
    /// [`MotivoMarcas::CampoFueraDeRango`] si `sesion` no mide entre 1 y 128 caracteres.
    pub fn nuevo(sesion: &str, agente: Agente) -> Result<ContextoDeMarcas, ErrorAlmacen> {
        acotar("sesion", sesion, 1, IDENTIFICADOR_MAX)?;
        Ok(ContextoDeMarcas {
            sesion: sesion.to_owned(),
            agente,
        })
    }
}

/// Una marca con su fecha.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marca {
    /// Nombre de la marca.
    pub nombre: String,
    /// Su valor.
    pub valor: String,
    /// Cuándo se puso por última vez (ms desde la época).
    pub creada_en: i64,
}

/// Guarda la marca `marca` del contexto con `valor`; si ya existía, la pisa (valor y fecha).
///
/// # Errors
///
/// [`MotivoMarcas::CampoFueraDeRango`] si `marca` no mide entre 1 y 64 caracteres o `valor` pasa de
/// 512; [`ErrorAlmacen`] si falla SQLite.
pub fn poner(
    t: &Transaccion<'_>,
    contexto: &ContextoDeMarcas,
    marca: &str,
    valor: &str,
) -> Result<(), ErrorAlmacen> {
    acotar("marca", marca, 1, MARCA_MAX)?;
    acotar("valor", valor, 0, VALOR_MAX)?;
    let ahora = t.lectura().ahora();
    t.conexion().preparar(PONER)?.ejecutar(&[
        &contexto.sesion.as_str(),
        &contexto.agente.como_texto(),
        &marca,
        &valor,
        &ahora,
    ])?;
    Ok(())
}

/// Valor de una marca del contexto, si existe.
///
/// # Errors
///
/// [`MotivoMarcas::CampoFueraDeRango`] si `marca` no mide entre 1 y 64 caracteres;
/// [`ErrorAlmacen`] si falla SQLite.
pub fn leer(
    l: &Lectura<'_>,
    contexto: &ContextoDeMarcas,
    marca: &str,
) -> Result<Option<String>, ErrorAlmacen> {
    acotar("marca", marca, 1, MARCA_MAX)?;
    // Base sin migrar: aún no existe la tabla y por tanto no hay marcas.
    if !tiene_esquema_de_capas(l.conexion())? {
        return Ok(None);
    }
    Ok(l.conexion().preparar(LEER)?.una(
        &[
            &contexto.sesion.as_str(),
            &contexto.agente.como_texto(),
            &marca,
        ],
        |f| f.texto(0).map(str::to_owned),
    )?)
}

/// Todas las marcas del contexto, `(marca, valor)` por orden de marca.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite.
pub fn listar(
    l: &Lectura<'_>,
    contexto: &ContextoDeMarcas,
) -> Result<Vec<(String, String)>, ErrorAlmacen> {
    // Base sin migrar: aún no existe la tabla y por tanto no hay marcas.
    if !tiene_esquema_de_capas(l.conexion())? {
        return Ok(Vec::new());
    }
    Ok(l.conexion().preparar(LISTAR)?.filas(
        &[&contexto.sesion.as_str(), &contexto.agente.como_texto()],
        |f| Ok((f.texto(0)?.to_owned(), f.texto(1)?.to_owned())),
    )?)
}

/// Las marcas del contexto cuyo nombre empieza por `prefijo`, con su fecha y la más antigua primero.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite.
pub fn listar_con_prefijo(
    l: &Lectura<'_>,
    contexto: &ContextoDeMarcas,
    prefijo: &str,
) -> Result<Vec<Marca>, ErrorAlmacen> {
    // Base sin migrar: aún no existe la tabla y por tanto no hay marcas.
    if !tiene_esquema_de_capas(l.conexion())? {
        return Ok(Vec::new());
    }
    Ok(l.conexion().preparar(LISTAR_CON_PREFIJO)?.filas(
        &[
            &contexto.sesion.as_str(),
            &contexto.agente.como_texto(),
            &prefijo,
        ],
        |f| {
            Ok(Marca {
                nombre: f.texto(0)?.to_owned(),
                valor: f.texto(1)?.to_owned(),
                creada_en: i64::leer(f, 2)?,
            })
        },
    )?)
}

/// Quita una marca del contexto, si está.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite.
pub fn quitar(
    t: &Transaccion<'_>,
    contexto: &ContextoDeMarcas,
    marca: &str,
) -> Result<(), ErrorAlmacen> {
    t.conexion().preparar(QUITAR)?.ejecutar(&[
        &contexto.sesion.as_str(),
        &contexto.agente.como_texto(),
        &marca,
    ])?;
    Ok(())
}

/// Borra las marcas de TODOS los agentes de una sesión (compactar o limpiar la sesión) menos las que
/// empiezan por `salvo`, cuyo dueño decide por su cuenta cuándo se olvidan. Devuelve cuántas.
///
/// # Errors
///
/// [`MotivoMarcas::CampoFueraDeRango`] si `sesion` no mide entre 1 y 128 caracteres;
/// [`ErrorAlmacen`] si falla SQLite.
pub fn borrar_sesion(t: &Transaccion<'_>, sesion: &str, salvo: &str) -> Result<u64, ErrorAlmacen> {
    acotar("sesion", sesion, 1, IDENTIFICADOR_MAX)?;
    Ok(t.conexion()
        .preparar(BORRAR_SESION)?
        .ejecutar(&[&sesion, &salvo])?)
}

/// Borra las marcas de un agente de una sesión (cierra un peón) sin tocar las de los demás.
/// Devuelve cuántas.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite.
pub fn borrar_agente(
    t: &Transaccion<'_>,
    contexto: &ContextoDeMarcas,
) -> Result<u64, ErrorAlmacen> {
    Ok(t.conexion()
        .preparar(BORRAR_AGENTE)?
        .ejecutar(&[&contexto.sesion.as_str(), &contexto.agente.como_texto()])?)
}

/// Borra las marcas puestas ANTES de `instante_ms` (ms desde la época), de cualquier contexto. Es
/// la limpieza de las que dejó una sesión que nunca se cerró. Devuelve cuántas.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite.
pub fn podar_anteriores_a(t: &Transaccion<'_>, instante_ms: i64) -> Result<u64, ErrorAlmacen> {
    Ok(t.conexion().preparar(PODAR)?.ejecutar(&[&instante_ms])?)
}
