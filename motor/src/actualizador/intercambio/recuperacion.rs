//! Recuperación tras un corte: una función PURA (`decidir`) que, con lo que dice el diario y lo
//! que se observa en `bin/`, devuelve un [`Plan`]; sin disco dentro. Quien la llama observa
//! (`observar`) y ejecuta el plan con el ejecutor de pasos. Es el patrón «máquina pura + enlace»
//! de la Colmena: la decisión se prueba en tabla sin tocar ficheros, y el enlace es fino.
//!
//! Cada fichero se reconoce por su HUELLA (la que anotó el diario), no por su nombre: un corte
//! puede dejar el anterior en `engram` o en `engram-anterior-<v>`, y el nombre solo no dice quién
//! es quién.
//!
//! Reglas (además de la tabla de `decidir`):
//! - Recuperar NUNCA borra: solo renombra y anota. Borrar es de la limpieza, bajo la regla de oro.
//! - Un diario ilegible o de otra forma es «no sé»: se informa y no se toca nada.
//! - Lo que el protocolo no puede producir (estados «imposibles»: un ejecutable ajeno, un
//!   conservado perdido) se informa y no se toca: adivinar con el ejecutable del usuario es peor
//!   que pedirle que mire.
//! - Una colocación a medias se DESHACE (vuelve el anterior: lo que había funcionaba); una ya
//!   hecha solo pendiente de anotar se COMPLETA (deshacerla en Windows abriría otro hueco); una
//!   vuelta a medias se completa.
//! - En `restaurando`, `bin/` no se toca mientras la base esté a medias: esa recuperación es de
//!   [`crate::actualizador::restauracion::recuperar`], que la deja deshecha (el diario vuelve a su
//!   origen) o hecha; con la base ya restaurada (`hecha`), aquí se emprende la vuelta al anterior.
//!
//! Puerta pública: [`Plan`], [`Situacion`], [`Desenlace`], [`Anomalia`], [`Observacion`],
//! [`Presente`].

use super::nombres::{Bin, Fichero};
use super::pasos::{cola_de_vuelta, huella_de, vuelta_sin_ejecutable, Estrategia, Paso};
use super::{Comprobacion, ErrorIntercambio};
use crate::actualizador::diario::{ErrorDiario, Fase, Lectura, Operacion, PasoRestauracion};
use crate::cifra::Huella;

/// Lo que se ve de `bin/engram`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Presente {
    /// Su huella.
    pub huella: Huella,
    /// ¿Pasa la comprobación «arranca y dice su versión»?
    pub arranca: bool,
}

/// Lo observado en `bin/` para decidir. Datos planos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observacion {
    /// `bin/engram`, si existe.
    pub ejecutable: Option<Presente>,
    /// Huella de `engram-anterior-<v>` de la operación del diario, si la hay y existe.
    pub conservado: Option<Huella>,
    /// Número de basura libre (por si el plan aparta algo).
    pub libre: u32,
}

/// Qué hay que hacer tras mirar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Nada: el estado es consistente.
    Nada(Situacion),
    /// Aplicar estos pasos, que llevan a este desenlace.
    Reparar {
        /// Pasos en orden.
        pasos: Vec<Paso>,
        /// Adónde llevan.
        desenlace: Desenlace,
    },
    /// No se toca nada; se informa.
    Informar(Anomalia),
}

/// El plan en palabras para el usuario (sale en «recuperación inmediata: …»): el desenlace y cuántos
/// pasos lleva, no el volcado de depuración de sus pasos.
impl std::fmt::Display for Plan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Nada(situacion) => write!(f, "no hay nada que reparar ({situacion})"),
            Self::Reparar { pasos, desenlace } => {
                write!(f, "{desenlace} ({} paso(s))", pasos.len())
            }
            Self::Informar(anomalia) => write!(f, "no se toca nada: {anomalia}"),
        }
    }
}

/// Estado consistente encontrado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Situacion {
    /// No hay operación en curso.
    SinOperacion,
    /// Se está preparando un nuevo; `bin/engram` es el de siempre.
    EnPreparacion,
    /// El nuevo está colocado y arranca, pero falta la prueba completa (confirmar o volver es del
    /// flujo: la recuperación no confirma sin probar).
    PendienteDePrueba,
    /// La restauración de la base está a medias: primero la recupera
    /// [`crate::actualizador::restauracion::recuperar`]; `bin/` no se toca.
    BaseARestaurar,
}

impl std::fmt::Display for Situacion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::SinOperacion => "no hay operación en curso",
            Self::EnPreparacion => "se está preparando una actualización",
            Self::PendienteDePrueba => "la versión nueva está colocada y falta probarla",
            Self::BaseARestaurar => "la restauración de la base está a medias",
        })
    }
}

/// Adónde lleva un plan de reparación.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desenlace {
    /// Vuelve a estar el anterior; el diario, en reposo.
    ColocacionDeshecha,
    /// El nuevo ya estaba en su sitio y arranca; el diario pasa a `colocado` (pendiente de
    /// prueba).
    ColocacionCompletada,
    /// Se termina de volver al anterior; el diario, en reposo.
    VueltaCompletada,
}

impl std::fmt::Display for Desenlace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::ColocacionDeshecha => "se deshace la colocación y vuelve el ejecutable anterior",
            Self::ColocacionCompletada => "se completa la colocación de la versión nueva",
            Self::VueltaCompletada => "se termina de volver al ejecutable anterior",
        })
    }
}

/// Por qué no se toca nada.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Anomalia {
    /// El diario existe pero no se entiende: «no sé».
    DiarioIlegible(ErrorDiario),
    /// No hay `bin/engram` y no hay de dónde reponerlo con certeza.
    SinEjecutable,
    /// `bin/engram` existe pero no arranca (y no hay operación que lo explique).
    EjecutableNoArranca,
    /// `bin/engram` no es ni el anterior ni el nuevo de la operación en curso.
    EjecutableAjeno,
    /// Hace falta el conservado de la operación y no está (o no es el anotado).
    ConservadoPerdido,
    /// El anterior está en `bin/engram` con el diario diciendo que el nuevo ya estaba colocado.
    Incoherente,
}

impl std::fmt::Display for Anomalia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DiarioIlegible(e) => write!(f, "el diario de actualización no se entiende ({e})"),
            Self::SinEjecutable => write!(
                f,
                "falta bin/engram y no hay de dónde reponerlo con certeza"
            ),
            Self::EjecutableNoArranca => write!(f, "bin/engram existe pero no arranca"),
            Self::EjecutableAjeno => write!(
                f,
                "bin/engram no es ni el anterior ni el nuevo de la actualización en curso"
            ),
            Self::ConservadoPerdido => write!(
                f,
                "falta el ejecutable anterior conservado que hace falta para volver"
            ),
            Self::Incoherente => write!(
                f,
                "bin/engram es el anterior y el diario dice que el nuevo ya estaba colocado"
            ),
        }
    }
}

/// Quién ocupa `bin/engram` respecto a la operación en curso.
enum Quien {
    Nadie,
    Anterior,
    Nuevo { arranca: bool },
    Ajeno,
}

fn quien(op: &Operacion, obs: &Observacion) -> Quien {
    match obs.ejecutable {
        None => Quien::Nadie,
        Some(p) if p.huella == op.huella_anterior() => Quien::Anterior,
        Some(p) if p.huella == op.huella_nueva() => Quien::Nuevo { arranca: p.arranca },
        Some(_) => Quien::Ajeno,
    }
}

/// La decisión. Tabla (E = quién ocupa `bin/engram`; C = el conservado anotado está intacto):
///
/// | Diario | E | C | Plan |
/// |---|---|---|---|
/// | ilegible | cualquiera | cualquiera | informar «no sé» |
/// | ausente, `reposo`, `preparando` | arranca | — | nada |
/// | ídem | no arranca / no está | — | informar |
/// | `colocando` | anterior | sí / no | deshacer (el conservado, si es copia del anterior, a la basura) |
/// | `colocando` | no está | sí | deshacer (conservado → `engram`) |
/// | `colocando` | nuevo que arranca | sí | completar la anotación (`colocado`) |
/// | `colocando` | nuevo que no arranca | sí | deshacer (el nuevo a la basura, el conservado a `engram`) |
/// | `colocado` | nuevo que arranca | sí | nada (pendiente de prueba) |
/// | `colocado` | nuevo que no arranca, o no está | sí | volver |
/// | `colocado` | anterior | — | informar (incoherente) |
/// | `volviendo` | nuevo / no está | sí | completar la vuelta |
/// | `restaurando` antes de `hecha` | cualquiera | cualquiera | nada (base a medias, no es de aquí) |
/// | `restaurando` `hecha` | nuevo / no está | sí | volver |
/// | `restaurando` `hecha` | anterior | — | informar (incoherente) |
/// | `volviendo` | anterior | sí / no | anotar reposo (el conservado sobrante, a la basura) |
/// | operación en curso | ajeno | — | informar |
/// | operación en curso | nuevo o no está | no | informar (sin camino de vuelta) |
pub(crate) fn decidir(lectura: &Lectura, obs: &Observacion, estrategia: Estrategia) -> Plan {
    let diario = match lectura {
        Lectura::Ausente => return sin_operacion(obs, Situacion::SinOperacion),
        Lectura::Ilegible(e) => return Plan::Informar(Anomalia::DiarioIlegible(e.clone())),
        Lectura::Valido(d) => d,
    };
    match *diario.fase() {
        Fase::Reposo => sin_operacion(obs, Situacion::SinOperacion),
        Fase::Preparando(_) => sin_operacion(obs, Situacion::EnPreparacion),
        Fase::Colocando(op) => colocando(&op, obs, estrategia),
        Fase::Colocado(op) => colocado(&op, obs, estrategia),
        Fase::Restaurando(r) => match r.paso {
            PasoRestauracion::Hecha => restaurada(&r.op, obs, estrategia),
            PasoRestauracion::Copiar | PasoRestauracion::Apartar | PasoRestauracion::Colocar => {
                Plan::Nada(Situacion::BaseARestaurar)
            }
        },
        Fase::Volviendo(op) => volviendo(&op, obs, estrategia),
    }
}

fn sin_operacion(obs: &Observacion, situacion: Situacion) -> Plan {
    match obs.ejecutable {
        Some(Presente { arranca: true, .. }) => Plan::Nada(situacion),
        Some(Presente { arranca: false, .. }) => Plan::Informar(Anomalia::EjecutableNoArranca),
        None => Plan::Informar(Anomalia::SinEjecutable),
    }
}

fn reparar(pasos: Vec<Paso>, desenlace: Desenlace) -> Plan {
    Plan::Reparar { pasos, desenlace }
}

/// Retira a la basura un conservado que es copia exacta del anterior que ya está en `engram` (el
/// enlace duro de un corte en POSIX): dejarlo ocuparía el hueco del conservado con un duplicado.
fn sobrante(op: &Operacion, obs: &Observacion) -> Option<Paso> {
    (obs.conservado == Some(op.huella_anterior())).then(|| Paso::Renombrar {
        de: Fichero::Conservado(op.anterior()),
        a: Fichero::Viejo(obs.libre),
        huella: op.huella_anterior(),
    })
}

fn colocando(op: &Operacion, obs: &Observacion, estrategia: Estrategia) -> Plan {
    let intacto = obs.conservado == Some(op.huella_anterior());
    match quien(op, obs) {
        Quien::Anterior => {
            let mut pasos: Vec<Paso> = sobrante(op, obs).into_iter().collect();
            pasos.push(Paso::Anotar(Fase::Reposo));
            reparar(pasos, Desenlace::ColocacionDeshecha)
        }
        Quien::Nadie if intacto => reparar(
            vuelta_sin_ejecutable(op).to_vec(),
            Desenlace::ColocacionDeshecha,
        ),
        Quien::Nadie => Plan::Informar(Anomalia::SinEjecutable),
        Quien::Nuevo { arranca: true } if intacto => reparar(
            vec![Paso::Anotar(Fase::Colocado(*op))],
            Desenlace::ColocacionCompletada,
        ),
        // Se deshace sin pasar por `colocado`: cada estado intermedio de estos renombrados
        // (sin ejecutable con el conservado intacto; el anterior en su sitio) vuelve a caer en
        // las filas de deshacer de `colocando`, así que un corte aquí también se recupera.
        Quien::Nuevo { arranca: false } if intacto => reparar(
            cola_de_vuelta(op, estrategia, obs.libre),
            Desenlace::ColocacionDeshecha,
        ),
        Quien::Nuevo { .. } => Plan::Informar(Anomalia::ConservadoPerdido),
        Quien::Ajeno => Plan::Informar(Anomalia::EjecutableAjeno),
    }
}

/// Anota `volviendo` y la sigue con `cola`: la vuelta que se emprende desde `colocado` o tras
/// restaurar la base.
fn emprender_vuelta(op: &Operacion, cola: impl IntoIterator<Item = Paso>) -> Plan {
    let mut pasos = vec![Paso::Anotar(Fase::Volviendo(*op))];
    pasos.extend(cola);
    reparar(pasos, Desenlace::VueltaCompletada)
}

fn colocado(op: &Operacion, obs: &Observacion, estrategia: Estrategia) -> Plan {
    match quien(op, obs) {
        Quien::Nuevo { arranca: true } if obs.conservado == Some(op.huella_anterior()) => {
            Plan::Nada(Situacion::PendienteDePrueba)
        }
        _ => restaurada(op, obs, estrategia),
    }
}

/// Con el nuevo en su sitio (o sin ejecutable) y el conservado intacto, se vuelve: es lo que
/// queda tras restaurar la base y lo que hace `colocado` cuando el nuevo no arranca.
fn restaurada(op: &Operacion, obs: &Observacion, estrategia: Estrategia) -> Plan {
    let intacto = obs.conservado == Some(op.huella_anterior());
    match quien(op, obs) {
        Quien::Nuevo { .. } if intacto => {
            emprender_vuelta(op, cola_de_vuelta(op, estrategia, obs.libre))
        }
        Quien::Nuevo { .. } => Plan::Informar(Anomalia::ConservadoPerdido),
        Quien::Nadie if intacto => emprender_vuelta(op, vuelta_sin_ejecutable(op)),
        Quien::Nadie => Plan::Informar(Anomalia::SinEjecutable),
        Quien::Anterior => Plan::Informar(Anomalia::Incoherente),
        Quien::Ajeno => Plan::Informar(Anomalia::EjecutableAjeno),
    }
}

fn volviendo(op: &Operacion, obs: &Observacion, estrategia: Estrategia) -> Plan {
    let intacto = obs.conservado == Some(op.huella_anterior());
    match quien(op, obs) {
        Quien::Nuevo { .. } if intacto => reparar(
            cola_de_vuelta(op, estrategia, obs.libre),
            Desenlace::VueltaCompletada,
        ),
        Quien::Nuevo { .. } => Plan::Informar(Anomalia::ConservadoPerdido),
        Quien::Nadie if intacto => reparar(
            vuelta_sin_ejecutable(op).to_vec(),
            Desenlace::VueltaCompletada,
        ),
        Quien::Nadie => Plan::Informar(Anomalia::SinEjecutable),
        Quien::Anterior => {
            let mut pasos: Vec<Paso> = sobrante(op, obs).into_iter().collect();
            pasos.push(Paso::Anotar(Fase::Reposo));
            reparar(pasos, Desenlace::VueltaCompletada)
        }
        Quien::Ajeno => Plan::Informar(Anomalia::EjecutableAjeno),
    }
}

/// Observa `bin/` para [`decidir`]: huella y comprobación de `bin/engram`, huella del conservado
/// de la operación anotada (si la hay) y un número de basura libre.
///
/// # Errors
/// [`ErrorIntercambio::Io`] si un fichero existe pero no se puede leer;
/// [`ErrorIntercambio::SinNombreLibre`].
pub(crate) fn observar(
    bin: &Bin,
    lectura: &Lectura,
    comprobar: Comprobacion<'_>,
) -> Result<Observacion, ErrorIntercambio> {
    let ejecutable = huella_de(bin.ejecutable())?.map(|huella| Presente {
        huella,
        arranca: comprobar(bin.ejecutable()).is_some(),
    });
    let op = match lectura {
        Lectura::Valido(d) => d.fase().operacion().copied(),
        Lectura::Ausente | Lectura::Ilegible(_) => None,
    };
    let conservado = match op {
        Some(op) => huella_de(&bin.conservado(op.anterior()))?,
        None => None,
    };
    Ok(Observacion {
        ejecutable,
        conservado,
        libre: bin.libre()?,
    })
}
