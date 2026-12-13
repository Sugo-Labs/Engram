//! Restauración de la copia previa de la base al volver al ejecutable anterior (pieza P6;
//! especificación del actualizador, 3.4 paso 10, 3.5 y 3.8): evalúa si hace falta
//! ([`evaluar`], que aplica la decisión pura de [`crate::actualizador::vuelta`]), la hace
//! ([`restaurar`]) anotando en el diario ANTES de cada paso, y la recupera tras un corte
//! ([`recuperar`], con la decisión pura de [`recuperacion`]).
//!
//! Reparto de dueños: el diario es dueño de las fases y de qué transición es legal
//! ([`crate::actualizador::diario`]); el almacén, de los ficheros de la base y de cómo se mueven
//! ([`crate::almacen::esquema::restauracion`]); este módulo solo encadena y decide. El actualizador
//! no abre la base: su esquema lo lee el almacén ([`crate::almacen::esquema::esquema_de_fichero`]),
//! sin migrar ni escribir.
//!
//! Secuencia de [`restaurar`] (cada anotación va antes de su paso):
//! `restaurando/copiar` → copia verificada al temporal → `restaurando/apartar` → base y laterales
//! apartados → `restaurando/colocar` → temporal renombrado a la base → `restaurando/hecha`.
//! Después, la vuelta del ejecutable es del intercambio
//! ([`crate::actualizador::intercambio::Vuelta::TrasRestaurar`]).
//!
//! Precondiciones: el testigo del cerrojo (en la firma) y el demonio PARADO (lo para el flujo; ver
//! la cabecera de [`crate::almacen::esquema::restauracion`] para lo que pasa si no).
//!
//! Orden tras un corte: primero [`recuperar`] (deja la base completa y el diario fuera de los
//! pasos intermedios) y después la recuperación del intercambio, que con `restaurando/hecha`
//! emprende la vuelta y con un paso intermedio no toca `bin/`.
//!
//! Puerta pública: [`evaluar`] con [`Pedida`] y [`Evaluacion`], [`restaurar`], [`recuperar`],
//! [`diagnosticar`], [`ErrorRestauracion`] y los tipos de [`recuperacion`].

pub mod recuperacion;

pub use recuperacion::{Accion, Anomalia, Desenlace, Plan};

use crate::actualizador::cerrojo::Testigo;
use crate::actualizador::diario::{
    CopiaBase, Diario, ErrorDiario, Fase, Lectura, Operacion, Origen, PasoRestauracion,
    Restauracion,
};
use crate::actualizador::vuelta::{self, Decision, Modo};
use crate::almacen::esquema::{esquema_de_fichero, restauracion as ficheros};
use crate::cifra::Huella;
use crate::error::ErrorAlmacen;
use std::fmt;
use std::path::Path;

/// Por qué falló una evaluación, una restauración o su recuperación.
#[derive(Debug)]
pub enum ErrorRestauracion {
    /// El diario no está en la fase que la petición exige; no se tocó nada.
    FaseInesperada {
        /// Fase exigida.
        esperada: &'static str,
        /// Fase hallada.
        hallada: &'static str,
    },
    /// Fallo del diario (paso ilegal o no se pudo guardar).
    Diario(ErrorDiario),
    /// Fallo de la base o de sus ficheros (incluida una copia que no pasa la verificación).
    Base(ErrorAlmacen),
    /// La decisión de la vuelta no es restaurar; no se tocó nada.
    NoProcede(Decision),
    /// La restauración falló a mitad; se recuperó en el acto.
    Interrumpido {
        /// Lo que falló.
        causa: Box<ErrorRestauracion>,
        /// Lo que hizo la recuperación inmediata, o por qué falló también.
        recuperacion: Result<Plan, Box<ErrorRestauracion>>,
    },
}

impl fmt::Display for ErrorRestauracion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FaseInesperada { esperada, hallada } => write!(
                f,
                "el diario está en «{hallada}» y la restauración exige «{esperada}»"
            ),
            Self::Diario(e) => write!(f, "{e}"),
            Self::Base(e) => write!(f, "{e}"),
            Self::NoProcede(Decision::Negarse(n)) => write!(f, "{n}"),
            Self::NoProcede(Decision::SinTocarBase) => write!(
                f,
                "no hace falta restaurar: el ejecutable anterior abre la base tal cual"
            ),
            Self::NoProcede(Decision::RestaurarCopia) => {
                write!(f, "la copia previa no está disponible para restaurar")
            }
            Self::Interrumpido {
                causa,
                recuperacion,
            } => match recuperacion {
                Ok(plan) => write!(f, "{causa} (recuperación inmediata: {plan})"),
                Err(e) => write!(f, "{causa} (y la recuperación inmediata falló: {e})"),
            },
        }
    }
}

impl std::error::Error for ErrorRestauracion {}

impl From<ErrorDiario> for ErrorRestauracion {
    fn from(e: ErrorDiario) -> Self {
        Self::Diario(e)
    }
}

impl From<ErrorAlmacen> for ErrorRestauracion {
    fn from(e: ErrorAlmacen) -> Self {
        Self::Base(e)
    }
}

/// Qué vuelta se pide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pedida {
    /// La de la colocación anotada (diario en `colocado`): la prueba del nuevo falló. Modo
    /// automático.
    DeLaColocada,
    /// Una vuelta a mano (diario en `reposo`) con esta operación: `anterior` es el conservado al
    /// que se vuelve y `nueva` el ejecutable actual (lo comprueba después el intercambio).
    Manual {
        /// La operación de la vuelta.
        op: Operacion,
        /// ¿Confirmó el usuario que acepta perder lo escrito desde la copia?
        confirmada: bool,
    },
}

/// Resultado de [`evaluar`]: lo observado y la decisión.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evaluacion {
    /// La operación de la vuelta.
    pub op: Operacion,
    /// De dónde empezaría la restauración.
    pub origen: Origen,
    /// Esquema de la base (`None` si no hay base).
    pub esquema_base: Option<u32>,
    /// Esquema máximo que abre el conservado (`None` si no se anotó).
    pub esquema_max: Option<u32>,
    /// La copia previa, solo si existe con su huella anotada y es de esta base.
    pub copia: Option<CopiaBase>,
    /// La decisión de [`vuelta::decidir`].
    pub decision: Decision,
}

/// Evalúa la vuelta pedida sobre la base `base` (ruta absoluta, la misma que se anotó con la
/// copia): lee el esquema de la base sin abrirla para escribir, el esquema máximo y la copia del
/// conservado en el diario, comprueba la huella de la copia y aplica [`vuelta::decidir`]. No toca
/// nada.
///
/// # Errors
/// [`ErrorRestauracion::FaseInesperada`] si el diario no está en la fase de la petición;
/// [`ErrorRestauracion::Diario`] si el conservado no está con su huella;
/// [`ErrorRestauracion::Base`] si la base existe y no es una base de Engram legible.
pub fn evaluar(
    diario: &Diario,
    base: &Path,
    pedida: Pedida,
) -> Result<Evaluacion, ErrorRestauracion> {
    let inesperada = |esperada| ErrorRestauracion::FaseInesperada {
        esperada,
        hallada: diario.fase().nombre(),
    };
    let (op, origen, modo) = match pedida {
        Pedida::DeLaColocada => match *diario.fase() {
            Fase::Colocado(op) => (op, Origen::Colocada, Modo::Automatica),
            _ => return Err(inesperada("colocado")),
        },
        Pedida::Manual { op, confirmada } => {
            if *diario.fase() != Fase::Reposo {
                return Err(inesperada("reposo"));
            }
            (op, Origen::Manual, Modo::Manual { confirmada })
        }
    };
    let conservado = diario
        .conservado(op.anterior())
        .filter(|c| c.huella == op.huella_anterior())
        .ok_or(ErrorDiario::SinConservado {
            version: op.anterior(),
        })?;
    let esquema_base = esquema_de_fichero(base)?;
    // Verificable = es de ESTA base y el fichero sigue con su huella. Si la ruta de la base
    // cambió desde la copia, restaurarla sería poner otra base: no cuenta.
    let copia = conservado
        .copia
        .clone()
        .filter(|c| c.base() == base)
        .filter(|c| Huella::de_fichero(c.copia()).ok() == Some(c.huella()));
    let decision = vuelta::decidir(esquema_base, conservado.esquema_max, copia.is_some(), modo);
    Ok(Evaluacion {
        op,
        origen,
        esquema_base,
        esquema_max: conservado.esquema_max,
        copia,
        decision,
    })
}

/// La anotación de `r` en el paso `paso`.
fn anotar_en(r: Restauracion, paso: PasoRestauracion) -> Accion {
    Accion::Anotar(Fase::Restaurando(Restauracion { paso, ..r }))
}

/// Las acciones de una restauración completa de `r`, cada paso anotado antes de darlo.
fn acciones_de(r: Restauracion) -> [Accion; 7] {
    [
        anotar_en(r, PasoRestauracion::Copiar),
        Accion::CopiarATemporal,
        anotar_en(r, PasoRestauracion::Apartar),
        Accion::Apartar,
        anotar_en(r, PasoRestauracion::Colocar),
        Accion::Colocar,
        anotar_en(r, PasoRestauracion::Hecha),
    ]
}

/// Restaura la copia previa sobre `base` si [`evaluar`] decide [`Decision::RestaurarCopia`] (lo
/// vuelve a evaluar aquí: nadie restaura sin esa decisión), anotando cada paso antes de darlo. Al
/// terminar, el diario queda en `restaurando/hecha` y la base es la copia; lo que había queda
/// apartado (`<base>.apartada-<n>` y sus laterales), nunca borrado.
///
/// # Errors
/// [`ErrorRestauracion::NoProcede`] si la decisión no es restaurar (no se tocó nada); los de
/// [`evaluar`]; [`ErrorRestauracion::Interrumpido`] si falla a mitad (se recupera en el acto:
/// antes de colocar, la base vuelve a ser la de antes).
pub fn restaurar(
    cerrojo: &Testigo,
    diario: &mut Diario,
    ruta_diario: &Path,
    base: &Path,
    pedida: Pedida,
) -> Result<(), ErrorRestauracion> {
    let ev = evaluar(diario, base, pedida)?;
    let (Decision::RestaurarCopia, Some(copia)) = (ev.decision, ev.copia) else {
        return Err(ErrorRestauracion::NoProcede(ev.decision));
    };
    let r = Restauracion {
        op: ev.op,
        origen: ev.origen,
        paso: PasoRestauracion::Copiar,
        apartado: ficheros::apartado_libre(copia.base())?,
    };
    let acciones = acciones_de(r);
    let Err(causa) = ejecutar(cerrojo, diario, ruta_diario, &copia, r.apartado, &acciones) else {
        return Ok(());
    };
    let mut lectura = Lectura::Valido(diario.clone());
    let recuperacion = recuperar(cerrojo, &mut lectura, ruta_diario).map_err(Box::new);
    if let Lectura::Valido(d) = lectura {
        *diario = d;
    }
    Err(ErrorRestauracion::Interrumpido {
        causa: Box::new(causa),
        recuperacion,
    })
}

/// Ejecuta `acciones` sobre la copia `copia` (su base es la que se restaura) y el apartado
/// `apartado`. Se detiene en la primera que falla: lo hecho es un prefijo, que la recuperación
/// sabe continuar o deshacer.
fn ejecutar(
    cerrojo: &Testigo,
    diario: &mut Diario,
    ruta_diario: &Path,
    copia: &CopiaBase,
    apartado: u32,
    acciones: &[Accion],
) -> Result<(), ErrorRestauracion> {
    let base = copia.base();
    for accion in acciones {
        match *accion {
            Accion::Anotar(fase) => diario.anotar(ruta_diario, fase)?,
            Accion::CopiarATemporal => {
                ficheros::copiar_a_temporal(cerrojo, copia.copia(), copia.huella(), base)?;
            }
            Accion::Apartar => ficheros::apartar(cerrojo, base, apartado)?,
            Accion::Colocar => ficheros::colocar(cerrojo, base, copia.huella())?,
            Accion::Devolver => ficheros::devolver(cerrojo, base, apartado)?,
            Accion::BorrarTemporal => ficheros::borrar_temporal(cerrojo, base)?,
        }
    }
    Ok(())
}

/// Lo que haría la recuperación: el plan y, si hay restauración en curso, su copia y apartado.
fn planificar(lectura: &Lectura) -> Result<(Plan, Option<(CopiaBase, u32)>), ErrorRestauracion> {
    let diario = match lectura {
        Lectura::Ausente => return Ok((Plan::Nada, None)),
        Lectura::Ilegible(_) => return Ok((Plan::Informar(Anomalia::DiarioIlegible), None)),
        Lectura::Valido(d) => d,
    };
    let Some(r) = diario.fase().restauracion().copied() else {
        return Ok((Plan::Nada, None));
    };
    let Some(copia) = diario
        .conservado(r.op.anterior())
        .and_then(|c| c.copia.clone())
    else {
        return Ok((Plan::Informar(Anomalia::SinCopiaAnotada), None));
    };
    let obs = ficheros::observar(copia.base(), r.apartado, copia.huella())?;
    Ok((recuperacion::decidir(&r, &obs), Some((copia, r.apartado))))
}

/// Recupera una restauración cortada: observa, decide con la tabla pura de [`recuperacion`] y
/// aplica el plan. Deja la base completa (la de antes o la copia, nunca una mezcla), no borra nada
/// apartado y es idempotente. Sin restauración en curso no hace nada; con el diario ilegible
/// informa sin tocar nada.
///
/// # Errors
/// [`ErrorRestauracion::Base`] al observar o al mover; [`ErrorRestauracion::Diario`] si no se
/// pudo anotar (lo hecho es un prefijo del plan: otra recuperación lo continúa).
pub fn recuperar(
    cerrojo: &Testigo,
    lectura: &mut Lectura,
    ruta_diario: &Path,
) -> Result<Plan, ErrorRestauracion> {
    let (plan, en_curso) = planificar(lectura)?;
    if let (Plan::Reparar { acciones, .. }, Some((copia, apartado)), Lectura::Valido(diario)) =
        (&plan, en_curso, lectura)
    {
        ejecutar(cerrojo, diario, ruta_diario, &copia, apartado, acciones)?;
    }
    Ok(plan)
}

/// Lo que haría [`recuperar`], sin hacerlo (para `doctor` y `verificar`, que solo informan).
///
/// # Errors
/// [`ErrorRestauracion::Base`] si un fichero existe pero no se puede leer.
pub fn diagnosticar(lectura: &Lectura) -> Result<Plan, ErrorRestauracion> {
    planificar(lectura).map(|(plan, _)| plan)
}

#[cfg(test)]
mod pruebas;
#[cfg(test)]
mod pruebas_cortes;
