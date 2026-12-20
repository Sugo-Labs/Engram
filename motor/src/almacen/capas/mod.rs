//! Registro de capas de preferencias (Engram 5.1.0): qué capas existen, cómo se validan sus
//! nombres, sus «cuándo» y sus patrones de fichero, y la única respuesta a «¿qué capas delata esta
//! ruta?».
//!
//! Es el ÚNICO dueño de esas reglas: el freno de escritura, el conjunto de preferencias y las
//! herramientas se las piden a este módulo y no recalculan nada. Una capa es un grupo con nombre de
//! preferencias; `base` no es una fila de aquí (es implícita, se carga siempre) y por eso su
//! nombre está reservado ([`CAPA_BASE`]).
//!
//! Patrón de `pendientes::handoff`: funciones libres; las lecturas reciben [`Lectura`] y las
//! escrituras la [`Transaccion`] de quien las llama, SIN abrir ninguna propia, porque el conjunto de
//! preferencias las compondrá dentro de la transacción de un plan (todo o nada).
//!
//! Lo leído de la base es entrada no fiable (regla B.9): una fila con `ficheros` que no es JSON, con
//! un patrón inválido o con un nombre fuera de regla da [`MotivoCapas::FilaCorrupta`], nunca un
//! pánico, y el JSON se acota antes de leerlo.
//!
//! Puerta pública: [`NombreDeCapa`], [`CuandoDeCapa`], [`PatronesDeCapa`], [`Capa`],
//! [`CambiosDeCapa`], [`CAPA_BASE`], [`listar_capas`], [`leer_capa`], [`capas_que_delata`],
//! [`delatadas_por`], [`crear_capa`], [`retocar_capa`], [`retirar_capa`] y, de [`patron`],
//! [`PatronDeFichero`] y [`RutaNormalizada`].

pub mod patron;

pub use patron::{PatronDeFichero, RutaNormalizada};

use crate::almacen::esquema::tiene_esquema_de_capas;
use crate::almacen::modelo::tipo_preferencia;
use crate::almacen::transaccion::{Lectura, Transaccion};
use crate::error::{ErrorAlmacen, MotivoCapas};
use crate::json::{self, Valor};

/// Nombre reservado de la capa base: implícita, siempre cargada, sin fila en `capas`. Es la única
/// fuente de la cadena; las fases que necesiten decir «base» la importan de aquí.
pub const CAPA_BASE: &str = "base";

/// Longitud máxima del nombre de una capa.
const NOMBRE_MAX: usize = 32;
/// Longitud máxima del «cuándo cargarla», en caracteres. El índice de capas lo pone en una línea
/// del arranque: más largo dejaría de ser una línea.
pub const CUANDO_MAX: usize = 200;
/// Patrones de fichero por capa como mucho.
pub const PATRONES_MAX: usize = 32;
/// Tope del JSON de `ficheros` que se acepta leer de la base: 32 patrones de 200 caracteres con
/// todos los escapes posibles caben de sobra; por encima, la fila está dañada o es hostil.
const FICHEROS_JSON_MAX: usize = 64 * 1024;
/// Caracteres de un texto externo que se conservan al citarlo en un error.
const CITA_MAX: usize = 64;

const LISTAR: &str =
    "SELECT nombre, cuando, ficheros, creada_en, actualizada_en FROM capas ORDER BY nombre";
const LEER: &str =
    "SELECT nombre, cuando, ficheros, creada_en, actualizada_en FROM capas WHERE nombre = ?1";
const INSERTAR: &str = "INSERT INTO capas (nombre, cuando, ficheros, creada_en, actualizada_en) VALUES (?1, ?2, ?3, ?4, ?4)";
/// `COALESCE` para que un cambio ausente conserve lo guardado SIN leer la fila antes: así se puede
/// retocar (y por tanto reparar) una capa cuyo otro campo esté dañado.
const RETOCAR: &str = "UPDATE capas SET cuando = COALESCE(?1, cuando), ficheros = COALESCE(?2, ficheros), actualizada_en = ?3 WHERE nombre = ?4";
const PREFERENCIAS_EN_LA_CAPA: &str = concat!(
    "SELECT COUNT(*) FROM memories WHERE type = '",
    tipo_preferencia!(),
    "' AND capa = ?1"
);
const RETIRAR: &str = "DELETE FROM capas WHERE nombre = ?1";

/// Envoltorio de un [`MotivoCapas`] en el error del almacén (único punto que lo construye).
pub(super) fn error_de_capas(motivo: MotivoCapas) -> ErrorAlmacen {
    ErrorAlmacen::Capas { motivo }
}

/// Cita acotada de un texto externo para un mensaje de error.
pub(super) fn recortado(texto: &str) -> String {
    let mut cita: String = texto.chars().take(CITA_MAX).collect();
    if texto.chars().nth(CITA_MAX).is_some() {
        cita.push('…');
    }
    cita
}

/// Nombre válido de capa: `[a-z0-9-]{1,32}` y distinto de [`CAPA_BASE`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NombreDeCapa(String);

impl NombreDeCapa {
    /// Valida `texto`.
    ///
    /// # Errors
    ///
    /// [`MotivoCapas::NombreInvalido`] si está vacío, pasa de 32 caracteres, lleva algo que no sea
    /// minúscula ASCII, dígito o guion, o es `base`.
    pub fn nuevo(texto: &str) -> Result<NombreDeCapa, ErrorAlmacen> {
        let invalido = |detalle| {
            error_de_capas(MotivoCapas::NombreInvalido {
                nombre: recortado(texto),
                detalle,
            })
        };
        let largo = texto.chars().count();
        if largo == 0 || largo > NOMBRE_MAX {
            return Err(invalido("debe tener entre 1 y 32 caracteres"));
        }
        if !texto
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err(invalido("solo admite minúsculas ASCII, dígitos y guiones"));
        }
        if texto == CAPA_BASE {
            return Err(invalido("«base» está reservado a la capa implícita"));
        }
        Ok(NombreDeCapa(texto.to_owned()))
    }

    /// El nombre.
    pub fn como_texto(&self) -> &str {
        &self.0
    }
}

/// «Cuándo cargar la capa»: una línea, no vacía, de hasta [`CUANDO_MAX`] caracteres. Se guarda
/// recortada de espacios.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CuandoDeCapa(String);

impl CuandoDeCapa {
    /// Valida `texto`.
    ///
    /// # Errors
    ///
    /// [`MotivoCapas::CuandoInvalido`] si lleva saltos de línea, queda vacío al recortarlo o pasa
    /// de [`CUANDO_MAX`] caracteres.
    pub fn nuevo(texto: &str) -> Result<CuandoDeCapa, ErrorAlmacen> {
        let invalido = |detalle| error_de_capas(MotivoCapas::CuandoInvalido { detalle });
        if texto.contains(['\n', '\r']) {
            return Err(invalido("debe ser una sola línea"));
        }
        let limpio = texto.trim();
        if limpio.is_empty() {
            return Err(invalido("está vacío"));
        }
        if limpio.chars().count() > CUANDO_MAX {
            return Err(invalido("tiene más de 200 caracteres"));
        }
        Ok(CuandoDeCapa(limpio.to_owned()))
    }

    /// El texto.
    pub fn como_texto(&self) -> &str {
        &self.0
    }
}

/// Patrones de fichero de una capa: a lo sumo [`PATRONES_MAX`]. Vacía = capa sin freno.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PatronesDeCapa(Vec<PatronDeFichero>);

impl PatronesDeCapa {
    /// Valida y compila cada patrón de `textos`, conservando el orden.
    ///
    /// # Errors
    ///
    /// [`MotivoCapas::DemasiadosPatrones`] si son más de [`PATRONES_MAX`] (se mira antes de
    /// compilar ninguno); el de [`PatronDeFichero::nuevo`] con el primero que no valga.
    pub fn nuevos<S: AsRef<str>>(textos: &[S]) -> Result<PatronesDeCapa, ErrorAlmacen> {
        if textos.len() > PATRONES_MAX {
            return Err(error_de_capas(MotivoCapas::DemasiadosPatrones {
                maximo: PATRONES_MAX,
                recibidos: textos.len(),
            }));
        }
        textos
            .iter()
            .map(|t| PatronDeFichero::nuevo(t.as_ref()))
            .collect::<Result<Vec<_>, _>>()
            .map(PatronesDeCapa)
    }

    /// Los patrones, en orden.
    pub fn como_lista(&self) -> &[PatronDeFichero] {
        &self.0
    }

    /// JSON con el que se guardan: lista de cadenas.
    fn a_json(&self) -> Result<String, ErrorAlmacen> {
        let lista = self
            .0
            .iter()
            .map(|p| Valor::Texto(p.como_texto().to_owned()))
            .collect();
        json::escribir(&Valor::Lista(lista)).map_err(|e| {
            error_de_capas(MotivoCapas::FilaCorrupta {
                nombre: String::new(),
                detalle: format!("no se pudo serializar `ficheros`: {e}"),
            })
        })
    }

    /// Inversa de [`PatronesDeCapa::a_json`], sobre texto NO fiable: acotado, JSON de una lista de
    /// cadenas y cada patrón dentro de regla. El error es un texto de detalle; quien llama lo
    /// envuelve con el nombre de la capa.
    fn de_json(texto: &str) -> Result<PatronesDeCapa, String> {
        if texto.len() > FICHEROS_JSON_MAX {
            return Err(format!("`ficheros` pasa de {FICHEROS_JSON_MAX} bytes"));
        }
        let valor = json::leer(texto).map_err(|e| e.to_string())?;
        let lista = valor
            .como_lista()
            .ok_or_else(|| "`ficheros` no es una lista".to_owned())?;
        let textos = lista
            .iter()
            .map(|v| {
                v.como_texto()
                    .ok_or_else(|| "`ficheros` lleva un elemento que no es texto".to_owned())
            })
            .collect::<Result<Vec<_>, _>>()?;
        PatronesDeCapa::nuevos(&textos).map_err(|e| e.to_string())
    }
}

/// Una capa tal como está en el registro. Datos planos: cada parte ya es un tipo validado y no hay
/// más invariante que proteger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capa {
    /// Nombre.
    pub nombre: NombreDeCapa,
    /// Cuándo cargarla.
    pub cuando: CuandoDeCapa,
    /// Patrones de fichero que la delatan (vacío = sin freno).
    pub ficheros: PatronesDeCapa,
    /// Instante de creación, ms desde la época.
    pub creada_en: i64,
    /// Instante del último retoque, ms desde la época.
    pub actualizada_en: i64,
}

/// Lo que se pide cambiar al retocar una capa; `None` deja el campo como está.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CambiosDeCapa {
    /// Nuevo «cuándo».
    pub cuando: Option<CuandoDeCapa>,
    /// Nueva lista de patrones (reemplaza a la anterior entera).
    pub ficheros: Option<PatronesDeCapa>,
}

/// Fila cruda de `capas`, antes de validarla.
type FilaCruda = (String, String, String, i64, i64);

/// Convierte una fila cruda en [`Capa`] validándola entera.
fn capa_de_fila(
    (nombre, cuando, ficheros, creada_en, actualizada_en): FilaCruda,
) -> Result<Capa, ErrorAlmacen> {
    let corrupta = |detalle: String| {
        error_de_capas(MotivoCapas::FilaCorrupta {
            nombre: recortado(&nombre),
            detalle,
        })
    };
    Ok(Capa {
        nombre: NombreDeCapa::nuevo(&nombre).map_err(|e| corrupta(e.to_string()))?,
        cuando: CuandoDeCapa::nuevo(&cuando).map_err(|e| corrupta(e.to_string()))?,
        ficheros: PatronesDeCapa::de_json(&ficheros).map_err(corrupta)?,
        creada_en,
        actualizada_en,
    })
}

/// Todas las capas, por orden de nombre (estable: lo usan el índice del arranque y el espejo).
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite; [`MotivoCapas::FilaCorrupta`] si alguna fila no se puede
/// interpretar.
pub fn listar_capas(l: &Lectura<'_>) -> Result<Vec<Capa>, ErrorAlmacen> {
    // Base aún sin migrar (solo lectura recién actualizada): no hay tabla `capas` y el significado
    // correcto es «no hay capas», no un error de SQL.
    if !tiene_esquema_de_capas(l.conexion())? {
        return Ok(Vec::new());
    }
    l.conexion()
        .preparar(LISTAR)?
        .filas(&[], |f| {
            Ok((
                f.texto(0)?.to_owned(),
                f.texto(1)?.to_owned(),
                f.texto(2)?.to_owned(),
                f.entero(3)?,
                f.entero(4)?,
            ))
        })?
        .into_iter()
        .map(capa_de_fila)
        .collect()
}

/// La capa `nombre`, si existe.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite; [`MotivoCapas::FilaCorrupta`] si la fila no se puede
/// interpretar.
pub fn leer_capa(l: &Lectura<'_>, nombre: &NombreDeCapa) -> Result<Option<Capa>, ErrorAlmacen> {
    // Misma razón que en `listar_capas`: sin migrar no hay registro y ninguna capa existe.
    if !tiene_esquema_de_capas(l.conexion())? {
        return Ok(None);
    }
    l.conexion()
        .preparar(LEER)?
        .una(&[&nombre.como_texto()], |f| {
            Ok((
                f.texto(0)?.to_owned(),
                f.texto(1)?.to_owned(),
                f.texto(2)?.to_owned(),
                f.entero(3)?,
                f.entero(4)?,
            ))
        })?
        .map(capa_de_fila)
        .transpose()
}

/// Nombres de las capas de `capas` con algún patrón que case con `ruta`, en el orden de `capas`
/// (sin repetidos: cada capa se mira una vez). Parte PURA de [`capas_que_delata`]: no lee la base,
/// de modo que se prueba sin ella.
///
/// # Errors
///
/// [`MotivoCapas::LimiteDePasos`] si alguna comparación agota su presupuesto: no se sabe si esa capa
/// se delata, y quien llama (el freno) decide qué hacer.
pub fn delatadas_por(capas: &[Capa], ruta: &str) -> Result<Vec<NombreDeCapa>, ErrorAlmacen> {
    // Con ningún patrón en juego (registro vacío o capas sin freno) se evita hasta normalizar la
    // ruta: es el camino de casi todas las escrituras.
    if capas.iter().all(|c| c.ficheros.como_lista().is_empty()) {
        return Ok(Vec::new());
    }
    let ruta = RutaNormalizada::nueva(ruta);
    let mut delatadas = Vec::new();
    for capa in capas {
        for patron in capa.ficheros.como_lista() {
            if patron.casa(&ruta)? {
                delatadas.push(capa.nombre.clone());
                break;
            }
        }
    }
    Ok(delatadas)
}

/// «¿Qué capas delata esta ruta?»: las del registro con algún patrón que case, por orden de nombre.
/// Es la única función que responde a eso.
///
/// # Errors
///
/// Los de [`listar_capas`] y [`delatadas_por`].
pub fn capas_que_delata(l: &Lectura<'_>, ruta: &str) -> Result<Vec<NombreDeCapa>, ErrorAlmacen> {
    delatadas_por(&listar_capas(l)?, ruta)
}

/// Crea una capa. Falla si ya existe.
///
/// No abre transacción: va dentro de la de quien llama.
///
/// # Errors
///
/// [`MotivoCapas::Existe`] si el nombre ya está; [`ErrorAlmacen`] si falla SQLite.
pub fn crear_capa(
    t: &Transaccion<'_>,
    nombre: &NombreDeCapa,
    cuando: &CuandoDeCapa,
    ficheros: &PatronesDeCapa,
) -> Result<(), ErrorAlmacen> {
    // Comprobación explícita y no la violación de la clave: así el error es de dominio y no un
    // código de SQLite, y dentro de una transacción `IMMEDIATE` nadie se cuela entre medias.
    if leer_capa(&t.lectura(), nombre)?.is_some() {
        return Err(error_de_capas(MotivoCapas::Existe {
            nombre: nombre.como_texto().to_owned(),
        }));
    }
    let ahora = t.lectura().ahora();
    t.conexion().preparar(INSERTAR)?.ejecutar(&[
        &nombre.como_texto(),
        &cuando.como_texto(),
        &ficheros.a_json()?,
        &ahora,
    ])?;
    Ok(())
}

/// Retoca el «cuándo» y/o los patrones de una capa y actualiza `actualizada_en`.
///
/// # Errors
///
/// [`MotivoCapas::SinCambios`] si no se pide nada; [`MotivoCapas::NoExiste`] si la capa no está;
/// [`ErrorAlmacen`] si falla SQLite.
pub fn retocar_capa(
    t: &Transaccion<'_>,
    nombre: &NombreDeCapa,
    cambios: &CambiosDeCapa,
) -> Result<(), ErrorAlmacen> {
    if cambios.cuando.is_none() && cambios.ficheros.is_none() {
        return Err(error_de_capas(MotivoCapas::SinCambios));
    }
    let cuando = cambios.cuando.as_ref().map(CuandoDeCapa::como_texto);
    let ficheros = cambios
        .ficheros
        .as_ref()
        .map(PatronesDeCapa::a_json)
        .transpose()?;
    let ahora = t.lectura().ahora();
    let tocadas = t.conexion().preparar(RETOCAR)?.ejecutar(&[
        &cuando,
        &ficheros,
        &ahora,
        &nombre.como_texto(),
    ])?;
    if tocadas == 0 {
        return Err(no_existe(nombre));
    }
    Ok(())
}

/// Retira una capa. Falla si queda alguna preferencia en ella: ninguna preferencia puede apuntar a
/// una capa que no existe.
///
/// # Errors
///
/// [`MotivoCapas::EnUso`] si quedan preferencias en la capa; [`MotivoCapas::NoExiste`] si no está;
/// [`ErrorAlmacen`] si falla SQLite.
pub fn retirar_capa(t: &Transaccion<'_>, nombre: &NombreDeCapa) -> Result<(), ErrorAlmacen> {
    let en_uso = t
        .conexion()
        .preparar(PREFERENCIAS_EN_LA_CAPA)?
        .una(&[&nombre.como_texto()], |f| f.entero(0))?
        .unwrap_or(0);
    if en_uso > 0 {
        return Err(error_de_capas(MotivoCapas::EnUso {
            nombre: nombre.como_texto().to_owned(),
            preferencias: u64::try_from(en_uso).unwrap_or(u64::MAX),
        }));
    }
    let retiradas = t
        .conexion()
        .preparar(RETIRAR)?
        .ejecutar(&[&nombre.como_texto()])?;
    if retiradas == 0 {
        return Err(no_existe(nombre));
    }
    Ok(())
}

fn no_existe(nombre: &NombreDeCapa) -> ErrorAlmacen {
    error_de_capas(MotivoCapas::NoExiste {
        nombre: nombre.como_texto().to_owned(),
    })
}

#[cfg(test)]
mod pruebas;
