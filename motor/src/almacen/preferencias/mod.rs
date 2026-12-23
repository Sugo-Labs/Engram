//! Conjunto de preferencias (Engram 5.1.0): leer el conjunto y su revisión; validar, simular y
//! aplicar un plan; calcular las cuentas; guardar la instantánea; restaurar una revisión.
//!
//! Es el ÚNICO dueño de la escritura de preferencias (filas `type = 'preference'` de `memories`)
//! y de la tabla `preferencias_revisiones`. Las capas se le piden al registro
//! ([`crate::almacen::capas`]); el borrado de una fila, a [`crate::almacen::memorias::borrar`]
//! (vectores, FTS, entidades y aristas en un solo camino).
//!
//! Reparto por responsabilidad:
//! - aquí: el modelo ([`Revision`], [`Origen`], [`IdEntrada`], [`Entrada`], [`FormaDeCapa`],
//!   [`Conjunto`]), la lectura del conjunto, su orden y la medida de una capa;
//! - [`textos`]: los textos validados que entran por un plan o una revisión;
//! - [`plan`] (y su JSON en `plan_json`): las operaciones y el plan con su validación de forma;
//! - [`simulacion`]: la función PURA que valida un plan contra un conjunto y da el resultado;
//! - [`cuentas`] e [`instantanea`]: lo que guarda cada revisión, con su JSON de ida y vuelta;
//! - [`historial`]: la tabla `preferencias_revisiones`;
//! - [`escritura`]: el SQL de las filas de preferencias (altas y cambios del plan);
//! - [`aplicacion`]: preparar contra la base y aplicar un plan, todo o nada (también la puerta del
//!   usuario en persona, [`aplicar_en_persona`]);
//! - [`propuestas`]: la tabla `preferencias_propuestas` (plan simulado a la espera del sí);
//! - [`repaso`]: qué capas ha leído en modo repaso una sesión y la regla «faltan estas capas».
//!
//! Invariante central (criterio 3 de la spec): una entrada solo desaparece por `fundir`, `partir`,
//! `retirar` o `restaurar`, y siempre consta en las cuentas con destino y motivo. La simulación lo
//! garantiza por construcción y la aplicación lo comprueba de nuevo sobre lo escrito.
//!
//! Puerta pública: [`TOPE_DE_CAPA`], [`SOBRECOSTE_POR_ENTRADA`], [`Revision`], [`Origen`],
//! [`IdEntrada`], [`Entrada`], [`FormaDeCapa`], [`Conjunto`], [`leer_conjunto`],
//! [`leer_conjunto_fechado`], [`Fechas`], [`medida_de_capa`], [`comparar_entradas`], [`nombre_visible`], [`capa_desde_texto`] y lo que
//! reexportan los submódulos ([`Plan`], [`Operacion`], [`NuevaEntrada`], [`Trigger`],
//! [`Leccion`], [`Motivo`], [`Resumen`], [`simular`], [`Simulacion`], [`Tocada`], [`Cuenta`], [`Destino`],
//! [`Instantanea`], [`revision_vigente`], [`listar_revisiones`], [`leer_revision`],
//! [`ResumenDeRevision`], [`RevisionGuardada`], [`preparar`], [`aplicar`], [`aplicar_en_persona`],
//! [`Aplicado`], [`Propuesta`], [`Repaso`] y [`Parte`]; `guardar_preferencia` solo con `cargo test`).

pub mod aplicacion;
pub mod cuentas;
pub mod escritura;
pub mod historial;
pub mod instantanea;
pub mod plan;
mod plan_json;
pub mod propuestas;
pub mod repaso;
pub mod simulacion;
pub mod textos;

pub use aplicacion::{aplicar, aplicar_en_persona, preparar, Aplicado};
pub use cuentas::{Cuenta, Destino};
#[cfg(test)]
pub use escritura::guardar_preferencia;
pub use historial::{
    leer_revision, listar_revisiones, revision_vigente, ResumenDeRevision, RevisionGuardada,
};
pub use instantanea::Instantanea;
pub use plan::{NuevaEntrada, Operacion, Plan};
pub use propuestas::{Propuesta, Propuesto};
pub use repaso::{Parte, Repaso};
pub use simulacion::{simular, Simulacion, Tocada};
pub use textos::{
    medida_del_cuerpo, palabras, Leccion, Motivo, Resumen, Trigger, CUANDO_PALABRAS_AVISO,
    CUERPO_AVISO,
};

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::fmt;

use super::capas::{listar_capas, Capa, CuandoDeCapa, NombreDeCapa, PatronesDeCapa, CAPA_BASE};
use super::esquema::tiene_esquema_de_capas;
use super::id::IdMemoria;
use super::modelo::{tipo_preferencia, CampoFila};
use super::transaccion::Lectura;
use crate::error::{ErrorAlmacen, MotivoPreferencias};

/// Tope de una capa (base incluida), en caracteres según [`medida_de_capa`], y de cualquier respuesta
/// de las herramientas de preferencias. Por encima, Claude Code desvía la respuesta a un fichero y el
/// modelo no la lee (spec §2): lo que no cabe se entrega en partes.
pub const TOPE_DE_CAPA: usize = 40_000;

/// Caracteres que se suman por entrada a su `trigger` y su `lesson` al medir una capa: acotan la
/// decoración que el render pone a cada entrada (cabecera con `#id`, separadores, saltos). El
/// render de la fase 4 prueba que cabe en esto.
pub const SOBRECOSTE_POR_ENTRADA: usize = 48;

/// Preferencias vigentes con su capa y su orden. Las supersedidas no cuentan (mismo criterio que
/// el espejo y `get_preferences`); el orden no va en el SQL porque su único dueño es
/// [`comparar_entradas`].
const LEER_ENTRADAS: &str = concat!(
    "SELECT id, capa, orden, trigger, lesson, created_at, updated_at FROM memories WHERE type = '",
    tipo_preferencia!(),
    "' AND superseded_by IS NULL"
);

/// Lo mismo para una base aún en esquema 2: sin las columnas `capa` y `orden`, que solo crea la
/// migración 3 (todas las preferencias son de la base y sin orden propio). Mismas columnas y mismo
/// orden que [`LEER_ENTRADAS`].
const LEER_ENTRADAS_SIN_MIGRAR: &str = concat!(
    "SELECT id, NULL, NULL, trigger, lesson, created_at, updated_at FROM memories WHERE type = '",
    tipo_preferencia!(),
    "' AND superseded_by IS NULL"
);

/// Envoltorio de un [`MotivoPreferencias`] en el error del almacén (único punto que lo construye).
pub(crate) fn error(motivo: MotivoPreferencias) -> ErrorAlmacen {
    ErrorAlmacen::Preferencias { motivo }
}

/// Error de fallo del motor (lo aplicado no cuadra con lo simulado).
pub(crate) fn incoherencia(detalle: impl Into<String>) -> ErrorAlmacen {
    error(MotivoPreferencias::Incoherencia {
        detalle: detalle.into(),
    })
}

/// Número de revisión del conjunto: entero no negativo. La vigente es el máximo de
/// `preferencias_revisiones` (0 con la tabla vacía); no se guarda en ningún otro sitio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Revision(i64);

impl Revision {
    /// La revisión de un conjunto que aún no tiene historial.
    pub const CERO: Revision = Revision(0);

    /// Valida `valor`.
    ///
    /// # Errors
    ///
    /// [`MotivoPreferencias::RevisionInvalida`] si es negativo.
    pub fn nueva(valor: i64) -> Result<Revision, ErrorAlmacen> {
        if valor < 0 {
            return Err(error(MotivoPreferencias::RevisionInvalida {
                valor: valor.to_string(),
            }));
        }
        Ok(Revision(valor))
    }

    /// El número.
    pub fn valor(self) -> i64 {
        self.0
    }

    /// La revisión que sigue a esta.
    ///
    /// # Errors
    ///
    /// [`MotivoPreferencias::RevisionInvalida`] si desbordaría (historial imposible de alcanzar:
    /// solo una base manipulada llega ahí).
    pub fn siguiente(self) -> Result<Revision, ErrorAlmacen> {
        self.0.checked_add(1).map(Revision).ok_or_else(|| {
            error(MotivoPreferencias::RevisionInvalida {
                valor: format!("{} + 1", self.0),
            })
        })
    }
}

impl fmt::Display for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Quién aplica un cambio. Conjunto cerrado: el texto que se guarda vive solo en
/// [`Origen::como_texto`] y su inversa.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origen {
    /// El modelo, por `set_preference` con propuesta y confirmación.
    Modelo,
    /// El usuario desde el panel.
    Panel,
    /// El usuario desde la extensión.
    Extension,
    /// Una restauración pedida fuera de un plan del modelo.
    Restauracion,
}

impl Origen {
    /// Todos, para quien tenga que recorrerlos.
    pub const TODOS: [Origen; 4] = [
        Origen::Modelo,
        Origen::Panel,
        Origen::Extension,
        Origen::Restauracion,
    ];

    /// Texto con el que se guarda en `preferencias_revisiones.origen`.
    pub fn como_texto(self) -> &'static str {
        match self {
            Origen::Modelo => "modelo",
            Origen::Panel => "panel",
            Origen::Extension => "extension",
            Origen::Restauracion => "restauracion",
        }
    }

    /// Inversa de [`Origen::como_texto`]; `None` si el texto no es ningún origen.
    pub fn desde_texto(texto: &str) -> Option<Origen> {
        Origen::TODOS.into_iter().find(|o| o.como_texto() == texto)
    }
}

/// Identificador de una entrada en una simulación: el real de una fila que ya existe (o que una
/// restauración reinserta con su id original) o uno PROVISIONAL de una entrada que el plan crea y
/// aún no tiene fila. El orden derivado pone los provisionales detrás de cualquier real, que es
/// donde caerá su id real (`AUTOINCREMENT` siempre da uno mayor que todos los usados).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum IdEntrada {
    /// Fila real de `memories`.
    Real(IdMemoria),
    /// Entrada nueva del plan, numerada desde 1 en el orden en que el plan la crea.
    Provisional(u32),
}

impl From<IdMemoria> for IdEntrada {
    fn from(id: IdMemoria) -> Self {
        IdEntrada::Real(id)
    }
}

impl fmt::Display for IdEntrada {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IdEntrada::Real(id) => write!(f, "#{id}"),
            IdEntrada::Provisional(n) => write!(f, "nueva {n}"),
        }
    }
}

/// Una preferencia del conjunto. `I` es el tipo de id: [`IdMemoria`] en lo leído de la base y
/// [`IdEntrada`] en una simulación. Datos planos: quien la produce ya validó cada parte.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entrada<I = IdMemoria> {
    /// Identificador.
    pub id: I,
    /// Capa; `None` = base.
    pub capa: Option<NombreDeCapa>,
    /// Orden dentro de la capa; `None` = al final.
    pub orden: Option<i64>,
    /// Cuándo aplica.
    pub trigger: String,
    /// La regla.
    pub lesson: String,
}

impl<I> Entrada<I> {
    /// La misma entrada con otro tipo de id.
    pub fn con_id<J>(self, id: J) -> Entrada<J> {
        Entrada {
            id,
            capa: self.capa,
            orden: self.orden,
            trigger: self.trigger,
            lesson: self.lesson,
        }
    }

    /// Mismo texto exacto (`trigger` y `lesson`).
    pub fn mismo_texto<J>(&self, otra: &Entrada<J>) -> bool {
        self.trigger == otra.trigger && self.lesson == otra.lesson
    }
}

/// Orden canónico de las entradas: la base primero y luego las capas por nombre; dentro de cada
/// capa, `orden` ascendente con los `None` al final y, a igualdad, `id` ascendente. Único dueño de
/// esta regla (lectura, simulación, instantánea y render la piden aquí).
pub fn comparar_entradas<I: Ord>(a: &Entrada<I>, b: &Entrada<I>) -> Ordering {
    a.capa
        .cmp(&b.capa)
        .then_with(|| a.orden.is_none().cmp(&b.orden.is_none()))
        .then_with(|| a.orden.cmp(&b.orden))
        .then_with(|| a.id.cmp(&b.id))
}

/// Nombre con que se enseña una capa (`base` para la implícita).
pub fn nombre_visible(capa: Option<&NombreDeCapa>) -> &str {
    capa.map_or(CAPA_BASE, NombreDeCapa::como_texto)
}

/// Inversa de [`nombre_visible`]: `"base"` es la capa implícita (`None`); cualquier otro texto
/// tiene que ser un nombre válido de capa.
///
/// # Errors
///
/// El de [`NombreDeCapa::nuevo`].
pub fn capa_desde_texto(texto: &str) -> Result<Option<NombreDeCapa>, ErrorAlmacen> {
    if texto == CAPA_BASE {
        return Ok(None);
    }
    NombreDeCapa::nuevo(texto).map(Some)
}

/// Medida de una capa (base con `capa = None`): por cada entrada suya, caracteres de `trigger`
/// más caracteres de `lesson` más [`SOBRECOSTE_POR_ENTRADA`]. Es la única función que la calcula;
/// el tope ([`TOPE_DE_CAPA`]) y quien informe del tamaño se la piden.
pub fn medida_de_capa<I>(entradas: &[Entrada<I>], capa: Option<&NombreDeCapa>) -> usize {
    entradas
        .iter()
        .filter(|e| e.capa.as_ref() == capa)
        .map(|e| {
            e.trigger
                .chars()
                .count()
                .saturating_add(e.lesson.chars().count())
                .saturating_add(SOBRECOSTE_POR_ENTRADA)
        })
        .fold(0usize, usize::saturating_add)
}

/// Una capa sin sus fechas: lo que define su contenido y lo que guarda una instantánea. Dos
/// capas con la misma forma son la misma capa a efectos del conjunto.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormaDeCapa {
    /// Nombre.
    pub nombre: NombreDeCapa,
    /// Cuándo cargarla.
    pub cuando: CuandoDeCapa,
    /// Patrones de fichero (vacío = sin freno).
    pub ficheros: PatronesDeCapa,
}

impl From<&Capa> for FormaDeCapa {
    fn from(c: &Capa) -> Self {
        FormaDeCapa {
            nombre: c.nombre.clone(),
            cuando: c.cuando.clone(),
            ficheros: c.ficheros.clone(),
        }
    }
}

/// El conjunto de preferencias en una revisión: las capas del registro (por nombre) y las
/// entradas en el orden de [`comparar_entradas`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conjunto {
    /// Revisión vigente al leerlo.
    pub revision: Revision,
    /// Capas del registro, por nombre.
    pub capas: Vec<Capa>,
    /// Entradas, en orden canónico.
    pub entradas: Vec<Entrada>,
}

impl Conjunto {
    /// El conjunto de una base sin preferencias ni capas (revisión 0): lo que usan quienes tienen
    /// que seguir adelante cuando la base no existe o no se pudo leer.
    pub fn vacio() -> Conjunto {
        Conjunto {
            revision: Revision::CERO,
            capas: Vec::new(),
            entradas: Vec::new(),
        }
    }

    /// Su instantánea (capas sin fechas y entradas), que es lo que se guarda en una revisión y lo
    /// que se compara al comprobar una aplicación o una restauración.
    pub fn instantanea(&self) -> Instantanea {
        Instantanea::de_conjunto(self)
    }
}

/// Lee el conjunto: revisión vigente, capas del registro y preferencias vigentes en orden
/// canónico.
///
/// # Errors
///
/// [`ErrorAlmacen`] si falla SQLite; los del registro de capas si una capa es ilegible;
/// [`MotivoPreferencias::FilaCorrupta`] si una preferencia apunta a una capa con nombre inválido o
/// que no está en el registro; [`MotivoPreferencias::RevisionInvalida`] si el historial guarda una
/// revisión negativa.
pub fn leer_conjunto(l: &Lectura<'_>) -> Result<Conjunto, ErrorAlmacen> {
    leer_conjunto_fechado(l).map(|(conjunto, _)| conjunto)
}

/// Fechas de una entrada en milisegundos epoch. Las entradas del conjunto no las llevan (no
/// forman parte de lo que una revisión guarda ni compara); solo las pide quien las ENSEÑA (panel y
/// REST), y las recibe en la misma lectura que el orden y la capa para no leer dos veces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fechas {
    /// Alta (`created_at`).
    pub creada_en: i64,
    /// Última modificación (`updated_at`), también cuando se «toca» sin cambiar el texto.
    pub actualizada_en: i64,
}

/// Como [`leer_conjunto`], más las fechas de cada entrada por id. Mismos errores.
///
/// # Errors
///
/// Los de [`leer_conjunto`].
pub fn leer_conjunto_fechado(
    l: &Lectura<'_>,
) -> Result<(Conjunto, HashMap<IdMemoria, Fechas>), ErrorAlmacen> {
    let revision = revision_vigente(l)?;
    let capas = listar_capas(l)?;
    let registradas: HashSet<&NombreDeCapa> = capas.iter().map(|c| &c.nombre).collect();
    // Base sin migrar: todas las preferencias están en la base y no hay capas ni orden propio.
    let consulta = if tiene_esquema_de_capas(l.conexion())? {
        LEER_ENTRADAS
    } else {
        LEER_ENTRADAS_SIN_MIGRAR
    };
    let filas = l.conexion().preparar(consulta)?.filas(&[], |f| {
        Ok((
            IdMemoria::leer(f, 0)?,
            f.opcional(1, |f, i| f.texto(i).map(str::to_owned))?,
            f.opcional(2, |f, i| f.entero(i))?,
            f.texto(3)?.to_owned(),
            f.texto(4)?.to_owned(),
            Fechas {
                creada_en: f.entero(5)?,
                actualizada_en: f.entero(6)?,
            },
        ))
    })?;
    let mut entradas = Vec::with_capacity(filas.len());
    let mut fechas = HashMap::with_capacity(filas.len());
    for (id, capa, orden, trigger, lesson, sus_fechas) in filas {
        fechas.insert(id, sus_fechas);
        let capa = match capa {
            None => None,
            Some(texto) => {
                let corrupta = |detalle: String| {
                    error(MotivoPreferencias::FilaCorrupta {
                        id: id.valor(),
                        detalle,
                    })
                };
                let nombre = NombreDeCapa::nuevo(&texto).map_err(|e| corrupta(e.to_string()))?;
                if !registradas.contains(&nombre) {
                    return Err(corrupta(format!(
                        "su capa «{}» no está en el registro",
                        nombre.como_texto()
                    )));
                }
                Some(nombre)
            }
        };
        entradas.push(Entrada {
            id,
            capa,
            orden,
            trigger,
            lesson,
        });
    }
    entradas.sort_by(comparar_entradas);
    Ok((
        Conjunto {
            revision,
            capas,
            entradas,
        },
        fechas,
    ))
}

#[cfg(test)]
mod pruebas;
#[cfg(test)]
mod pruebas_aplicacion;
#[cfg(test)]
mod pruebas_azar;
#[cfg(test)]
mod pruebas_plan;
#[cfg(test)]
mod pruebas_propuestas;
